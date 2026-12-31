#![cfg(feature = "dev")]
//! Acceptance tests for `windows-msix` part A (YARD #38): manifest generation,
//! XSD validation against the pinned MSIX SDK schemas with `xmllint`, 50/150/44
//! pixel logo generation, and CLI/bundler behaviour with `--format msix
//! --manifest-only` on any host.
//!
//! Seams required by these tests:
//! - In `yard_build_config`:
//!   - `yard_build_config::MsixConfig` (`pub identity_name: String`,
//!     `pub publisher: String`, `pub publisher_display_name: String`,
//!     `pub version: Option<String>`, deriving `Debug, Clone, PartialEq, Eq`)
//!   - `yard_build_config::WindowsRelease::msix: Option<MsixConfig>`
//! - In `xtask`:
//!   - `xtask::WindowsFormat` (`#[derive(clap::ValueEnum, Debug, Clone, Copy, Default, PartialEq, Eq)]`
//!     with `#[default] Inno` and `Msix`)
//!   - `xtask::MsixProfile` (`#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]`
//!     with `Store` and `Sideload`)
//!   - New public fields on `xtask::WindowsArgs` (with `Default` keeping Inno +
//!     ZIP as default so existing tests stay unchanged):
//!     - `pub format: WindowsFormat` (`--format`)
//!     - `pub msix_profile: Option<MsixProfile>` (`--msix-profile`)
//!     - `pub manifest_only: bool` (`--manifest-only`)
//!     - `pub arch: Option<String>` (`--arch`)
//!   - `xtask::MsixPreview` (`#[derive(Debug, Clone, PartialEq, Eq)]` with
//!     `pub manifest: PathBuf`, `pub assets: PathBuf`)
//!   - `xtask::preview_msix(options: &WindowsArgs, host: &WindowsHost, interrupt: &Interrupt, runner: &mut dyn Runner) -> Result<MsixPreview, Failure>`
//!   - `xtask::msix_manifest(product: &yard_build_config::BuildConfig, profile: MsixProfile) -> Result<String, String>`

#[allow(dead_code)]
mod support;

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use clap::Parser;
use support::{FakeRunner, tempdir, under_test};
use xtask::{
    Interrupt, MsixPreview, MsixProfile, WindowsArgs, WindowsFormat, WindowsHost, WindowsSecrets,
    bundle_windows, msix_manifest, preview_msix,
};
use yard_build_config::{BuildConfig, MsixConfig};

const NS_FOUNDATION: &str = "http://schemas.microsoft.com/appx/manifest/foundation/windows10";
const NS_UAP: &str = "http://schemas.microsoft.com/appx/manifest/uap/windows10";
const NS_UAP3: &str = "http://schemas.microsoft.com/appx/manifest/uap/windows10/3";
const NS_UAP10: &str = "http://schemas.microsoft.com/appx/manifest/uap/windows10/10";
const NS_RESCAP: &str =
    "http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities";

#[derive(Parser)]
struct TestWindowsCli {
    #[command(flatten)]
    args: WindowsArgs,
}

fn solid_icon(path: &Path, rgba: [u8; 4]) {
    let image = image::RgbaImage::from_pixel(512, 512, image::Rgba(rgba));
    image
        .save_with_format(path, image::ImageFormat::Png)
        .unwrap();
}

fn write_msix_fixture(folder: &Path, header: &str, extra: &str, icon_rgba: [u8; 4]) -> PathBuf {
    solid_icon(&folder.join("icon.png"), icon_rgba);
    let path = folder.join("product.toml");
    std::fs::write(&path, format!("{header}\nicon = \"icon.png\"\n{extra}")).unwrap();
    path
}

fn basic_msix_fixture(folder: &Path, version: &str, msix_version: Option<&str>) -> PathBuf {
    let version_line = msix_version
        .map(|v| format!("version = {v:?}\n"))
        .unwrap_or_default();
    write_msix_fixture(
        folder,
        &format!(
            "name = \"Lab\"\n\
             version = {version:?}\n\
             identifier = \"test.yard.lab\"\n\
             url_scheme = \"yardlab\""
        ),
        &format!(
            "\n[release.windows.msix]\n\
             identity_name = \"Contoso.YardLab\"\n\
             publisher = \"CN=Contoso Test, O=Contoso, C=US\"\n\
             publisher_display_name = \"Contoso Ltd\"\n\
             {version_line}"
        ),
        [200, 40, 60, 255],
    )
}

fn toml_basic_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if (c as u32) < 0x20 || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {
                out.push_str(&format!("\\u{:04X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn file_types_msix_fixture(folder: &Path) -> PathBuf {
    write_msix_fixture(
        folder,
        "name = \"Lab\"\n\
         version = \"1.0.0\"\n\
         identifier = \"test.yard.lab\"\n\
         url_scheme = \"yardlab\"",
        "\n[[file_types]]\n\
         name = \"Lab & Notes\"\n\
         extensions = [\"labnote\", \"ln\"]\n\
         mime_type = \"application/x-labnote\"\n\
         rank = \"owner\"\n\
         \n\
         [[file_types]]\n\
         name = \"Lab Text\"\n\
         extensions = [\"lab-text\"]\n\
         mime_type = \"text/x-labnote\"\n\
         role = \"viewer\"\n\
         \n\
         [[file_types]]\n\
         name = \"Lab Data\"\n\
         extensions = [\"1lab+data\"]\n\
         mime_type = \"application/vnd.lab+data\"\n\
         rank = \"alternate\"\n\
         \n\
         [release.windows.msix]\n\
         identity_name = \"Contoso.YardLab\"\n\
         publisher = \"CN=Contoso Test, O=Contoso, C=US\"\n\
         publisher_display_name = \"Contoso Ltd\"\n",
        [30, 120, 210, 255],
    )
}

fn escaping_msix_fixture(folder: &Path) -> PathBuf {
    write_msix_fixture(
        folder,
        "name = \"Lab & Co 'Plus'\"\n\
         version = \"1.4.2\"\n\
         identifier = \"test.yard.escaping\"\n\
         url_scheme = \"yard-esc\"",
        "\n[[file_types]]\n\
         name = \"A & B <Doc> \\\"v1\\\" 'draft'\"\n\
         extensions = [\"escdoc\"]\n\
         mime_type = \"application/x-escdoc\"\n\
         \n\
         [release.windows.msix]\n\
         identity_name = \"Contoso.Escaping-Test\"\n\
         publisher = \"CN=\\\"Contoso & Sons, Inc.\\\", O=A & B, C=US\"\n\
         publisher_display_name = \"Contoso & <Partners> \\\"Ltd\\\" 'Co'\"\n",
        [45, 160, 90, 255],
    )
}

fn non_windows_host(system: &str) -> WindowsHost {
    WindowsHost {
        system: system.into(),
        path: None,
        program_files_x86: None,
        system_root: None,
        xtask: None,
    }
}

fn fake_windows_host(temp: &Path) -> WindowsHost {
    let inno = temp.join("inno");
    std::fs::create_dir_all(&inno).unwrap();
    std::fs::write(inno.join("ISCC.exe"), b"").unwrap();
    let root = temp.join("Windows");
    std::fs::create_dir_all(root.join("System32")).unwrap();
    for tool in ["tar.exe", "certutil.exe"] {
        std::fs::write(root.join("System32").join(tool), b"").unwrap();
    }
    WindowsHost {
        system: "windows".into(),
        path: Some(inno.into_os_string()),
        program_files_x86: None,
        system_root: Some(root.into_os_string()),
        xtask: None,
    }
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

fn parse_well_formed_manifest(xml: &str) -> roxmltree::Document<'_> {
    assert_well_formed_xml(xml);
    roxmltree::Document::parse(xml).expect("manifest must be well-formed XML")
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

fn assert_no_cargo_build(runner: &FakeRunner) {
    assert!(
        !runner.commands.iter().any(|cmd| {
            cmd.program == "cargo" && cmd.args.first().map(String::as_str) == Some("build")
        }),
        "expected no `cargo build` invocation: {:?}",
        runner.commands
    );
}

fn dir_snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        if !dir.exists() {
            return;
        }
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .display()
                    .to_string()
                    .replace('\\', "/");
                out.push((rel, std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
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

fn assert_png_size_and_color(path: &Path, expected_size: (u32, u32), expected_rgba: [u8; 4]) {
    let bytes = std::fs::read(path)
        .unwrap_or_else(|err| panic!("expected logo PNG at {}: {err}", path.display()));
    let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .unwrap_or_else(|err| panic!("logo at {} is not a valid PNG: {err}", path.display()))
        .to_rgba8();
    assert_eq!(
        decoded.dimensions(),
        expected_size,
        "unexpected decoded dimensions for {}",
        path.display()
    );
    let center = decoded
        .get_pixel(expected_size.0 / 2, expected_size.1 / 2)
        .0;
    for channel in 0..4 {
        let diff = center[channel].abs_diff(expected_rgba[channel]);
        assert!(
            diff <= 2,
            "logo {} center pixel {center:?} does not match product icon {expected_rgba:?}",
            path.display()
        );
    }
}

#[test]
fn msix_manifest_contains_required_elements_attributes_and_protocol() {
    let temp = tempdir();
    let cfg_path = basic_msix_fixture(temp.path(), "1.2.3", None);
    let product = yard_build_config::read(&cfg_path).unwrap();

    for profile in [MsixProfile::Store, MsixProfile::Sideload] {
        let xml = msix_manifest(&product, profile).unwrap();
        assert!(
            xml.trim_start()
                .to_ascii_lowercase()
                .starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?>"),
            "manifest should start with UTF-8 XML declaration: {xml}"
        );

        let doc = parse_well_formed_manifest(&xml);
        let root = doc.root_element();
        assert_eq!(root.tag_name().namespace(), Some(NS_FOUNDATION));
        assert_eq!(root.tag_name().name(), "Package");

        let identity = child_ns(root, NS_FOUNDATION, "Identity").expect("Identity element");
        assert_eq!(identity.attribute("Name"), Some("Contoso.YardLab"));
        assert_eq!(
            identity.attribute("Publisher"),
            Some("CN=Contoso Test, O=Contoso, C=US")
        );
        assert_eq!(identity.attribute("ProcessorArchitecture"), Some("x64"));
        assert_eq!(identity.attribute("Version"), Some("1.2.3.0"));

        let properties = child_ns(root, NS_FOUNDATION, "Properties").expect("Properties element");
        assert_eq!(
            child_ns(properties, NS_FOUNDATION, "DisplayName").and_then(|n| n.text()),
            Some("Lab")
        );
        assert_eq!(
            child_ns(properties, NS_FOUNDATION, "PublisherDisplayName").and_then(|n| n.text()),
            Some("Contoso Ltd")
        );
        let logo_50 = child_ns(properties, NS_FOUNDATION, "Logo")
            .and_then(|n| n.text())
            .expect("Properties/Logo");
        assert!(logo_50.ends_with(".png"), "50px logo path: {logo_50:?}");

        let deps = child_ns(root, NS_FOUNDATION, "Dependencies").expect("Dependencies element");
        let tdf = child_ns(deps, NS_FOUNDATION, "TargetDeviceFamily").expect("TargetDeviceFamily");
        assert_eq!(tdf.attribute("Name"), Some("Windows.Desktop"));
        assert_eq!(tdf.attribute("MinVersion"), Some("10.0.19041.0"));
        let max_ver = tdf
            .attribute("MaxVersionTested")
            .and_then(parse_version_quad)
            .expect("MaxVersionTested must be a valid version quad");
        assert!(
            max_ver >= (10, 0, 19041, 0),
            "MaxVersionTested must be >= 10.0.19041.0, got {max_ver:?}"
        );

        let resources = child_ns(root, NS_FOUNDATION, "Resources").expect("Resources element");
        let lang_resources: Vec<_> = resources
            .children()
            .filter(|n| {
                n.is_element()
                    && n.tag_name().namespace() == Some(NS_FOUNDATION)
                    && n.tag_name().name() == "Resource"
            })
            .collect();
        assert_eq!(lang_resources.len(), 1, "expected one Resource language");
        let language = lang_resources[0]
            .attribute("Language")
            .expect("Resource/@Language");
        assert!(!language.trim().is_empty());

        let apps = child_ns(root, NS_FOUNDATION, "Applications").expect("Applications element");
        let app = child_ns(apps, NS_FOUNDATION, "Application").expect("Application element");
        assert!(app.attribute("Id").is_some_and(|id| !id.is_empty()));
        assert_eq!(app.attribute("Executable"), Some("Lab.exe"));
        assert_eq!(
            app.attribute("EntryPoint"),
            Some("Windows.FullTrustApplication")
        );
        assert_eq!(
            app.attribute((NS_UAP10, "RuntimeBehavior")),
            Some("packagedClassicApp")
        );
        assert_eq!(app.attribute((NS_UAP10, "TrustLevel")), Some("mediumIL"));

        let visual = child_ns(app, NS_UAP, "VisualElements").expect("uap:VisualElements");
        assert_eq!(visual.attribute("DisplayName"), Some("Lab"));
        assert!(
            visual
                .attribute("Description")
                .is_some_and(|d| !d.trim().is_empty())
        );
        assert!(
            visual
                .attribute("BackgroundColor")
                .is_some_and(|c| !c.trim().is_empty())
        );
        let logo_150 = visual
            .attribute("Square150x150Logo")
            .expect("Square150x150Logo");
        let logo_44 = visual
            .attribute("Square44x44Logo")
            .expect("Square44x44Logo");
        assert!(logo_150.ends_with(".png"), "150px logo path: {logo_150:?}");
        assert!(logo_44.ends_with(".png"), "44px logo path: {logo_44:?}");
        let distinct_logos: BTreeSet<&str> = [logo_50, logo_150, logo_44].into_iter().collect();
        assert_eq!(
            distinct_logos.len(),
            3,
            "the 50, 150, and 44 pixel logos must use distinct paths: {distinct_logos:?}"
        );

        let extensions = child_ns(app, NS_FOUNDATION, "Extensions").expect("Extensions element");
        let ext_nodes: Vec<_> = extensions
            .children()
            .filter(|n| {
                n.is_element()
                    && matches!(n.tag_name().namespace(), Some(NS_UAP) | Some(NS_UAP3))
                    && n.tag_name().name() == "Extension"
            })
            .collect();
        assert_eq!(
            ext_nodes.len(),
            1,
            "product without file_types should have only the protocol extension"
        );
        let proto_ext = ext_nodes[0];
        assert_eq!(proto_ext.attribute("Category"), Some("windows.protocol"));
        let proto = child_any_ns(proto_ext, &[NS_UAP, NS_UAP3], "Protocol")
            .expect("Protocol child inside windows.protocol extension");
        assert_eq!(proto.attribute("Name"), Some("yardlab"));
        assert_eq!(
            extension_parameters(proto_ext, proto),
            Some("\"%1\""),
            "protocol extension must pass \"%1\""
        );

        let caps = child_ns(root, NS_FOUNDATION, "Capabilities").expect("Capabilities element");
        let run_full_trust = caps.children().any(|n| {
            n.is_element()
                && n.tag_name().namespace() == Some(NS_RESCAP)
                && n.tag_name().name() == "Capability"
                && n.attribute("Name") == Some("runFullTrust")
        });
        assert!(
            run_full_trust,
            "Capabilities must include rescap:runFullTrust"
        );
    }
}

#[test]
fn msix_manifest_file_type_associations_preserve_declared_order_and_pass_percent_1() {
    let temp = tempdir();
    let cfg_path = file_types_msix_fixture(temp.path());
    let product = yard_build_config::read(&cfg_path).unwrap();

    let xml = msix_manifest(&product, MsixProfile::Store).unwrap();
    let doc = parse_well_formed_manifest(&xml);
    let root = doc.root_element();
    let app = child_ns(
        child_ns(root, NS_FOUNDATION, "Applications").unwrap(),
        NS_FOUNDATION,
        "Application",
    )
    .unwrap();
    let extensions = child_ns(app, NS_FOUNDATION, "Extensions").unwrap();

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
        3,
        "expected one windows.fileTypeAssociation per [[file_types]]"
    );

    let expected: &[(&str, &[&str])] = &[
        ("Lab & Notes", &[".labnote", ".ln"]),
        ("Lab Text", &[".lab-text"]),
        ("Lab Data", &[".1lab+data"]),
    ];
    let mut seen_names = BTreeSet::new();

    for (ext_node, (expected_display, expected_exts)) in fta_exts.iter().zip(expected) {
        let fta = child_any_ns(*ext_node, &[NS_UAP, NS_UAP3], "FileTypeAssociation")
            .expect("FileTypeAssociation child");
        let fta_name = fta.attribute("Name").expect("FileTypeAssociation/@Name");
        assert!(
            !fta_name.is_empty()
                && fta_name.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'-' | b'_' | b'.')),
            "FileTypeAssociation/@Name must match ST_FTAName: {fta_name:?}"
        );
        assert!(
            seen_names.insert(fta_name.to_owned()),
            "FileTypeAssociation/@Name must be unique: {fta_name:?}"
        );
        assert_eq!(
            extension_parameters(*ext_node, fta),
            Some("\"%1\""),
            "fileTypeAssociation must pass \"%1\""
        );

        let display_name = child_ns(fta, NS_UAP, "DisplayName")
            .and_then(|n| n.text())
            .expect("uap:DisplayName inside FileTypeAssociation");
        assert_eq!(display_name, *expected_display);

        let supported = child_ns(fta, NS_UAP, "SupportedFileTypes")
            .expect("uap:SupportedFileTypes inside FileTypeAssociation");
        let file_types: Vec<&str> = supported
            .children()
            .filter(|n| {
                n.is_element()
                    && matches!(n.tag_name().namespace(), Some(NS_UAP) | Some(NS_UAP10))
                    && n.tag_name().name() == "FileType"
            })
            .map(|n| n.text().unwrap_or_default())
            .collect();
        assert_eq!(
            file_types.as_slice(),
            *expected_exts,
            "extensions must keep declared order"
        );
    }
}

#[test]
fn msix_manifest_version_override_store_rules_and_missing_msix_config() {
    let temp = tempdir();

    // Product version derived as major.minor.patch.0.
    let cfg = basic_msix_fixture(temp.path(), "2.5.9", None);
    let product = yard_build_config::read(&cfg).unwrap();
    for profile in [MsixProfile::Store, MsixProfile::Sideload] {
        let xml = msix_manifest(&product, profile).unwrap();
        let doc = parse_well_formed_manifest(&xml);
        let id = child_ns(doc.root_element(), NS_FOUNDATION, "Identity").unwrap();
        assert_eq!(id.attribute("Version"), Some("2.5.9.0"));
    }

    // Override takes precedence even when product.version has a prerelease suffix.
    let dir_override = tempdir();
    let cfg = basic_msix_fixture(dir_override.path(), "1.2.3-rc.1", Some("1.2.3.0"));
    let product = yard_build_config::read(&cfg).unwrap();
    for profile in [MsixProfile::Store, MsixProfile::Sideload] {
        let xml = msix_manifest(&product, profile).unwrap();
        let doc = parse_well_formed_manifest(&xml);
        let id = child_ns(doc.root_element(), NS_FOUNDATION, "Identity").unwrap();
        assert_eq!(id.attribute("Version"), Some("1.2.3.0"));
    }

    // Non-zero revision: allowed for sideload, refused for store.
    for rev_version in ["1.2.3.4", "0.1.0.1"] {
        let dir = tempdir();
        let cfg = basic_msix_fixture(dir.path(), "0.1.0", Some(rev_version));
        let product = yard_build_config::read(&cfg).unwrap();

        let sideload_xml = msix_manifest(&product, MsixProfile::Sideload)
            .unwrap_or_else(|e| panic!("sideload should allow {rev_version}: {e}"));
        let doc = parse_well_formed_manifest(&sideload_xml);
        let id = child_ns(doc.root_element(), NS_FOUNDATION, "Identity").unwrap();
        assert_eq!(id.attribute("Version"), Some(rev_version));

        let err = msix_manifest(&product, MsixProfile::Store)
            .expect_err("store profile must refuse non-zero revision");
        assert!(
            !err.is_empty(),
            "store version refusal should explain why: {err}"
        );
    }

    // Zero major version from product.version: allowed for sideload, refused for store.
    for (product_ver, expected_quad) in [("0.1.0", "0.1.0.0"), ("0.0.1", "0.0.1.0")] {
        let dir = tempdir();
        let cfg = basic_msix_fixture(dir.path(), product_ver, None);
        let product = yard_build_config::read(&cfg).unwrap();

        let sideload_xml = msix_manifest(&product, MsixProfile::Sideload)
            .unwrap_or_else(|e| panic!("sideload should allow {product_ver}: {e}"));
        let doc = parse_well_formed_manifest(&sideload_xml);
        let id = child_ns(doc.root_element(), NS_FOUNDATION, "Identity").unwrap();
        assert_eq!(id.attribute("Version"), Some(expected_quad));

        let err = msix_manifest(&product, MsixProfile::Store)
            .expect_err("store profile must refuse zero major version from product.version");
        assert!(
            !err.is_empty(),
            "store zero-major refusal should explain why: {err}"
        );
    }

    // Zero major version from msix.version override: allowed for sideload, refused for store.
    for zero_major_override in ["0.1.0.0", "0.0.0.0", "0.9.5.0"] {
        let dir = tempdir();
        let cfg = basic_msix_fixture(dir.path(), "1.2.3", Some(zero_major_override));
        let product = yard_build_config::read(&cfg).unwrap();

        let sideload_xml = msix_manifest(&product, MsixProfile::Sideload).unwrap_or_else(|e| {
            panic!("sideload should allow override {zero_major_override}: {e}")
        });
        let doc = parse_well_formed_manifest(&sideload_xml);
        let id = child_ns(doc.root_element(), NS_FOUNDATION, "Identity").unwrap();
        assert_eq!(id.attribute("Version"), Some(zero_major_override));

        let err = msix_manifest(&product, MsixProfile::Store)
            .expect_err("store profile must refuse zero major version override");
        assert!(
            !err.is_empty(),
            "store zero-major override refusal should explain why: {err}"
        );
    }

    // A 0.x product version with a non-zero major override is accepted for store.
    {
        let dir = tempdir();
        let cfg = basic_msix_fixture(dir.path(), "0.1.0", Some("1.0.0.0"));
        let product = yard_build_config::read(&cfg).unwrap();
        let store_xml = msix_manifest(&product, MsixProfile::Store)
            .expect("store profile should accept non-zero major override on 0.x product");
        let doc = parse_well_formed_manifest(&store_xml);
        let id = child_ns(doc.root_element(), NS_FOUNDATION, "Identity").unwrap();
        assert_eq!(id.attribute("Version"), Some("1.0.0.0"));
    }

    // Unusable product.version without override is refused for both profiles.
    for bad_product_version in ["1.2.3-beta.1", "1.0", "70000.0.0"] {
        let dir = tempdir();
        let cfg = basic_msix_fixture(dir.path(), bad_product_version, None);
        let product = yard_build_config::read(&cfg).unwrap();
        for profile in [MsixProfile::Store, MsixProfile::Sideload] {
            assert!(
                msix_manifest(&product, profile).is_err(),
                "product version {bad_product_version:?} without msix.version must be refused"
            );
        }
    }

    // Missing [release.windows.msix] is refused.
    let plain = yard_build_config::read(&under_test("plain")).unwrap();
    assert!(msix_manifest(&plain, MsixProfile::Store).is_err());
    assert!(msix_manifest(&plain, MsixProfile::Sideload).is_err());
}

#[test]
fn msix_manifest_refuses_invalid_identity_names_directly() {
    let mut base = yard_build_config::read(&under_test("plain")).unwrap();
    let too_long = "a".repeat(51);
    for bad in [
        "ab",
        too_long.as_str(),
        "bad_name",
        "bad name",
        "CON",
        "CON.App",
        "xn--yard",
        "Contoso.App.",
    ] {
        base.windows.msix = Some(MsixConfig {
            identity_name: bad.into(),
            publisher: "CN=Contoso".into(),
            publisher_display_name: "Contoso".into(),
            version: None,
        });
        for profile in [MsixProfile::Store, MsixProfile::Sideload] {
            assert!(
                msix_manifest(&base, profile).is_err(),
                "identity_name {bad:?} must be refused for {profile:?}"
            );
        }
    }
}

#[test]
fn msix_manifest_and_preview_refuse_xml_invalid_characters_before_writing() {
    let temp = tempdir();
    let base_cfg = basic_msix_fixture(temp.path(), "1.0.0", None);
    let base = yard_build_config::read(&base_cfg).unwrap();

    let xml_invalid_chars = [
        '\u{FFFE}', '\u{FFFF}', '\u{0000}', '\u{0007}', '\u{000B}', '\u{000C}', '\u{001F}',
    ];

    // 1. Direct msix_manifest calls refuse XML-invalid chars in each manifest
    //    field, naming the field.
    for bad_char in xml_invalid_chars {
        let mut bad_id = base.clone();
        bad_id.windows.msix.as_mut().unwrap().identity_name = format!("Contoso{bad_char}Lab");
        let mut bad_pub = base.clone();
        bad_pub.windows.msix.as_mut().unwrap().publisher = format!("CN=Contoso{bad_char}Test");
        let mut bad_display = base.clone();
        bad_display
            .windows
            .msix
            .as_mut()
            .unwrap()
            .publisher_display_name = format!("Contoso{bad_char}Ltd");
        let mut bad_name = base.clone();
        bad_name.name = format!("Lab{bad_char}App");

        for (label, product, expected_field) in [
            ("identity_name", &bad_id, "identity_name"),
            ("publisher", &bad_pub, "publisher"),
            (
                "publisher_display_name",
                &bad_display,
                "publisher_display_name",
            ),
            ("product name", &bad_name, "name"),
        ] {
            for profile in [MsixProfile::Store, MsixProfile::Sideload] {
                let Err(err) = msix_manifest(product, profile) else {
                    panic!(
                        "msix_manifest must refuse U+{:04X} in {label} ({profile:?})",
                        bad_char as u32
                    );
                };
                let lower = err.to_ascii_lowercase();
                assert!(
                    lower.contains(expected_field),
                    "error for {label} (U+{:04X}) should name {expected_field:?}: {err}",
                    bad_char as u32
                );
                if expected_field == "name" {
                    assert!(
                        !lower.contains("identity_name")
                            && !lower.contains("publisher_display_name"),
                        "product name error should name `name`, not another field: {err}"
                    );
                }
            }
        }
    }

    // 2. End-to-end preview_msix refuses configs with XML-invalid characters
    //    naming the field before writing anything to --out.
    let existing_out = temp.path().join("existing-out");
    std::fs::create_dir_all(&existing_out).unwrap();
    std::fs::write(existing_out.join("keep.txt"), b"untouched").unwrap();
    let before = dir_snapshot(&existing_out);

    for (idx, bad_char) in ['\u{FFFE}', '\u{FFFF}', '\u{000B}'].into_iter().enumerate() {
        let cases = [
            (
                "identity_name",
                "Lab".to_owned(),
                format!("Contoso{bad_char}Lab"),
                "CN=Contoso Test".to_owned(),
                "Contoso Ltd".to_owned(),
                "identity_name",
            ),
            (
                "publisher",
                "Lab".to_owned(),
                "Contoso.Lab".to_owned(),
                format!("CN=Contoso{bad_char}Test"),
                "Contoso Ltd".to_owned(),
                "publisher",
            ),
            (
                "publisher_display_name",
                "Lab".to_owned(),
                "Contoso.Lab".to_owned(),
                "CN=Contoso Test".to_owned(),
                format!("Contoso{bad_char}Ltd"),
                "publisher_display_name",
            ),
            (
                "product name",
                format!("Lab{bad_char}App"),
                "Contoso.Lab".to_owned(),
                "CN=Contoso Test".to_owned(),
                "Contoso Ltd".to_owned(),
                "name",
            ),
        ];

        for (case_idx, (label, prod_name, id_name, publisher, display_name, expected_field)) in
            cases.into_iter().enumerate()
        {
            let cfg_dir = temp.path().join(format!("xml-bad-{idx}-{case_idx}"));
            std::fs::create_dir_all(&cfg_dir).unwrap();
            let cfg_path = write_msix_fixture(
                &cfg_dir,
                &format!(
                    "name = {}\n\
                     version = \"1.0.0\"\n\
                     identifier = \"test.yard.lab\"\n\
                     url_scheme = \"yardlab\"",
                    toml_basic_string(&prod_name)
                ),
                &format!(
                    "\n[release.windows.msix]\n\
                     identity_name = {}\n\
                     publisher = {}\n\
                     publisher_display_name = {}\n",
                    toml_basic_string(&id_name),
                    toml_basic_string(&publisher),
                    toml_basic_string(&display_name),
                ),
                [200, 40, 60, 255],
            );

            let absent_out = temp.path().join(format!("absent-{idx}-{case_idx}"));
            for out_dir in [&existing_out, &absent_out] {
                let args = WindowsArgs {
                    config: Some(cfg_path.clone()),
                    out: Some(out_dir.clone()),
                    format: WindowsFormat::Msix,
                    msix_profile: Some(MsixProfile::Store),
                    manifest_only: true,
                    arch: Some("x64".into()),
                    ..WindowsArgs::default()
                };
                let mut runner = FakeRunner::new(temp.path());
                let Err(err) = preview_msix(
                    &args,
                    &non_windows_host("macos"),
                    &Interrupt::default(),
                    &mut runner,
                ) else {
                    panic!(
                        "preview_msix must refuse U+{:04X} in {label}",
                        bad_char as u32
                    );
                };
                assert!(
                    err.is_refusal(),
                    "{label} U+{:04X} should be a refusal: {err:?}",
                    bad_char as u32
                );
                let lower = err.reason.to_ascii_lowercase();
                assert!(
                    lower.contains(expected_field),
                    "preview refusal for {label} U+{:04X} should name {expected_field:?}: {err}",
                    bad_char as u32
                );
                assert!(
                    runner.commands.is_empty(),
                    "refusal must not run any commands: {:?}",
                    runner.commands
                );
            }
            assert_eq!(
                dir_snapshot(&existing_out),
                before,
                "{label} refusal must leave existing --out untouched"
            );
            assert!(
                !absent_out.exists(),
                "{label} refusal must not create --out"
            );
        }
    }
}

#[test]
fn msix_manifest_and_preview_refuse_xml_invalid_file_type_names_and_product_values() {
    let temp = tempdir();
    let base_cfg = file_types_msix_fixture(temp.path());
    let base = yard_build_config::read(&base_cfg).unwrap();

    let xml_invalid_chars = [
        '\u{FFFE}', '\u{FFFF}', '\u{0000}', '\u{0007}', '\u{000B}', '\u{000C}', '\u{001F}',
    ];

    // 1. Direct msix_manifest calls refuse XML-1.0-invalid characters in
    //    [[file_types]] names (first and later entries) and every other
    //    product value the manifest inserts that the config reader lets
    //    through (`name`, and `version` when `msix.version` is absent),
    //    naming the offending field.
    for bad_char in xml_invalid_chars {
        let mut bad_ft0 = base.clone();
        bad_ft0.file_types[0].name = format!("Doc{bad_char}Name");

        let mut bad_ft1 = base.clone();
        bad_ft1.file_types[1].name = format!("Notes{bad_char}Type");

        let mut bad_name = base.clone();
        bad_name.name = format!("Lab{bad_char}App");

        let mut bad_version = base.clone();
        bad_version.version = format!("1.0.0{bad_char}");

        for (label, product, expected_tokens) in [
            ("file_types[0].name", &bad_ft0, &["file_types", "name"][..]),
            ("file_types[1].name", &bad_ft1, &["file_types", "name"][..]),
            ("product name", &bad_name, &["name"][..]),
            ("product version", &bad_version, &["version"][..]),
        ] {
            for profile in [MsixProfile::Store, MsixProfile::Sideload] {
                let Err(err) = msix_manifest(product, profile) else {
                    panic!(
                        "msix_manifest must refuse U+{:04X} in {label} ({profile:?})",
                        bad_char as u32
                    );
                };
                let lower = err.to_ascii_lowercase();
                for token in expected_tokens {
                    assert!(
                        lower.contains(token),
                        "error for {label} (U+{:04X}) should name {token:?}: {err}",
                        bad_char as u32
                    );
                }
                if label == "product name" {
                    assert!(
                        !lower.contains("identity_name")
                            && !lower.contains("publisher_display_name")
                            && !lower.contains("file_types"),
                        "product name error should name `name`, not another field: {err}"
                    );
                }
            }
        }
    }

    // 2. End-to-end preview_msix refuses configs containing XML-1.0-invalid
    //    characters in [[file_types]] names (including U+FFFE and U+FFFF,
    //    which pass file_types control-char checks) and other manifest-inserted
    //    product values (`name`, `version`), naming the field before writing
    //    anything to --out.
    let existing_out = temp.path().join("existing-out");
    std::fs::create_dir_all(&existing_out).unwrap();
    std::fs::write(existing_out.join("keep.txt"), b"untouched").unwrap();
    std::fs::write(existing_out.join("AppxManifest.xml"), b"previous-manifest").unwrap();
    let before = dir_snapshot(&existing_out);

    struct PreviewXmlCase<'a> {
        label: &'a str,
        prod_name: String,
        prod_version: String,
        ft0_name: String,
        ft1_name: String,
        expected_tokens: &'a [&'a str],
    }

    for (idx, bad_char) in ['\u{FFFE}', '\u{FFFF}', '\u{000B}'].into_iter().enumerate() {
        let cases = [
            PreviewXmlCase {
                label: "file_types[0].name",
                prod_name: "Lab".to_owned(),
                prod_version: "1.0.0".to_owned(),
                ft0_name: format!("Doc{bad_char}Name"),
                ft1_name: "Lab Text".to_owned(),
                expected_tokens: &["file_types", "name"],
            },
            PreviewXmlCase {
                label: "file_types[1].name",
                prod_name: "Lab".to_owned(),
                prod_version: "1.0.0".to_owned(),
                ft0_name: "Lab Notes".to_owned(),
                ft1_name: format!("Notes{bad_char}Type"),
                expected_tokens: &["file_types", "name"],
            },
            PreviewXmlCase {
                label: "product name",
                prod_name: format!("Lab{bad_char}App"),
                prod_version: "1.0.0".to_owned(),
                ft0_name: "Lab Notes".to_owned(),
                ft1_name: "Lab Text".to_owned(),
                expected_tokens: &["name"],
            },
            PreviewXmlCase {
                label: "product version",
                prod_name: "Lab".to_owned(),
                prod_version: format!("1.0.0{bad_char}"),
                ft0_name: "Lab Notes".to_owned(),
                ft1_name: "Lab Text".to_owned(),
                expected_tokens: &["version"],
            },
        ];

        for (case_idx, case) in cases.into_iter().enumerate() {
            let PreviewXmlCase {
                label,
                prod_name,
                prod_version,
                ft0_name,
                ft1_name,
                expected_tokens,
            } = case;
            let cfg_dir = temp.path().join(format!("xml-ft-bad-{idx}-{case_idx}"));
            std::fs::create_dir_all(&cfg_dir).unwrap();
            let cfg_path = write_msix_fixture(
                &cfg_dir,
                &format!(
                    "name = {}\n\
                     version = {}\n\
                     identifier = \"test.yard.lab\"\n\
                     url_scheme = \"yardlab\"",
                    toml_basic_string(&prod_name),
                    toml_basic_string(&prod_version),
                ),
                &format!(
                    "\n[[file_types]]\n\
                     name = {}\n\
                     extensions = [\"txt\"]\n\
                     mime_type = \"text/plain\"\n\
                     \n\
                     [[file_types]]\n\
                     name = {}\n\
                     extensions = [\"note\"]\n\
                     mime_type = \"text/x-note\"\n\
                     \n\
                     [release.windows.msix]\n\
                     identity_name = \"Contoso.Lab\"\n\
                     publisher = \"CN=Contoso\"\n\
                     publisher_display_name = \"Contoso\"\n",
                    toml_basic_string(&ft0_name),
                    toml_basic_string(&ft1_name),
                ),
                [200, 40, 60, 255],
            );

            for profile in [MsixProfile::Store, MsixProfile::Sideload] {
                let absent_out = temp
                    .path()
                    .join(format!("absent-ft-{idx}-{case_idx}-{profile:?}"));
                for out_dir in [&existing_out, &absent_out] {
                    let args = WindowsArgs {
                        config: Some(cfg_path.clone()),
                        out: Some(out_dir.clone()),
                        format: WindowsFormat::Msix,
                        msix_profile: Some(profile),
                        manifest_only: true,
                        arch: Some("x64".into()),
                        ..WindowsArgs::default()
                    };
                    let mut runner = FakeRunner::new(temp.path());
                    let Err(err) = preview_msix(
                        &args,
                        &non_windows_host("macos"),
                        &Interrupt::default(),
                        &mut runner,
                    ) else {
                        panic!(
                            "preview_msix must refuse U+{:04X} in {label} ({profile:?})",
                            bad_char as u32
                        );
                    };
                    assert!(
                        err.is_refusal(),
                        "{label} U+{:04X} ({profile:?}) should be a refusal: {err:?}",
                        bad_char as u32
                    );
                    let lower = err.reason.to_ascii_lowercase();
                    for token in expected_tokens {
                        assert!(
                            lower.contains(token),
                            "preview refusal for {label} U+{:04X} ({profile:?}) should name {token:?}: {err}",
                            bad_char as u32
                        );
                    }
                    if label == "product name" {
                        assert!(
                            !lower.contains("identity_name")
                                && !lower.contains("publisher_display_name")
                                && !lower.contains("file_types"),
                            "preview refusal for product name should name `name`, not another field: {err}"
                        );
                    }
                    assert!(
                        runner.commands.is_empty(),
                        "refusal must not run any commands: {:?}",
                        runner.commands
                    );
                }
                assert_eq!(
                    dir_snapshot(&existing_out),
                    before,
                    "{label} ({profile:?}) refusal must leave existing --out untouched"
                );
                assert!(
                    !absent_out.exists(),
                    "{label} ({profile:?}) refusal must not create --out"
                );
            }
        }
    }
}

#[test]
fn msix_manifest_xml_escapes_special_characters_and_round_trips() {
    let temp = tempdir();
    let cfg_path = escaping_msix_fixture(temp.path());
    let product = yard_build_config::read(&cfg_path).unwrap();

    let xml = msix_manifest(&product, MsixProfile::Store).unwrap();
    assert!(
        xml.contains("&amp;")
            && xml.contains("&lt;")
            && xml.contains("&gt;")
            && xml.contains("&quot;"),
        "expected XML entity escaping in raw manifest: {xml}"
    );
    assert!(
        !xml.contains("<Partners>") && !xml.contains("<Doc>"),
        "unescaped angle brackets must never appear as raw tags: {xml}"
    );

    let doc = parse_well_formed_manifest(&xml);
    let root = doc.root_element();
    let identity = child_ns(root, NS_FOUNDATION, "Identity").unwrap();
    assert_eq!(
        identity.attribute("Publisher"),
        Some("CN=\"Contoso & Sons, Inc.\", O=A & B, C=US")
    );
    let props = child_ns(root, NS_FOUNDATION, "Properties").unwrap();
    assert_eq!(
        child_ns(props, NS_FOUNDATION, "DisplayName").and_then(|n| n.text()),
        Some("Lab & Co 'Plus'")
    );
    assert_eq!(
        child_ns(props, NS_FOUNDATION, "PublisherDisplayName").and_then(|n| n.text()),
        Some("Contoso & <Partners> \"Ltd\" 'Co'")
    );

    let app = child_ns(
        child_ns(root, NS_FOUNDATION, "Applications").unwrap(),
        NS_FOUNDATION,
        "Application",
    )
    .unwrap();
    let visual = child_ns(app, NS_UAP, "VisualElements").unwrap();
    assert_eq!(visual.attribute("DisplayName"), Some("Lab & Co 'Plus'"));

    let extensions = child_ns(app, NS_FOUNDATION, "Extensions").unwrap();
    let fta_ext = extensions
        .children()
        .find(|n| n.is_element() && n.attribute("Category") == Some("windows.fileTypeAssociation"))
        .unwrap();
    let fta = child_any_ns(fta_ext, &[NS_UAP, NS_UAP3], "FileTypeAssociation").unwrap();
    assert_eq!(
        child_ns(fta, NS_UAP, "DisplayName").and_then(|n| n.text()),
        Some("A & B <Doc> \"v1\" 'draft'")
    );
}

#[test]
fn msix_manifest_validates_against_pinned_schemas_with_xmllint() {
    let dir = schema_dir();
    assert!(dir.join("LICENSE").is_file(), "MIT LICENSE must be pinned");
    assert!(
        dir.join("README.md").is_file(),
        "schema README must be pinned"
    );
    assert!(
        dir.join("AppxManifestSchema.xsd").is_file(),
        "AppxManifestSchema.xsd must be pinned"
    );

    let Some(xmllint) = find_xmllint() else {
        eprintln!("skipping MSIX schema validation: xmllint is not installed on this host");
        return;
    };

    let temp = tempdir();

    // Case 1: app/yard's own product (`0.1.0`) with a test MSIX profile.
    // Sideload accepts `0.1.0` directly; Store requires a non-zero major
    // version via override.
    let yard_config_path = xtask::repository().join("app/yard/product.toml");
    let mut yard_sideload = yard_build_config::read(&yard_config_path).unwrap();
    yard_sideload.windows.msix = Some(MsixConfig {
        identity_name: "vn.risotech.yard".into(),
        publisher: "CN=Yard Test Publisher, O=Yard Test, C=US".into(),
        publisher_display_name: "Yard Test".into(),
        version: None,
    });
    let mut yard_store = yard_sideload.clone();
    yard_store.windows.msix.as_mut().unwrap().version = Some("1.0.0.0".into());

    // Case 2: product with multiple [[file_types]].
    let ft_dir = tempdir();
    let ft_product = yard_build_config::read(&file_types_msix_fixture(ft_dir.path())).unwrap();

    // Case 3: product with escaping-heavy values.
    let esc_dir = tempdir();
    let esc_product = yard_build_config::read(&escaping_msix_fixture(esc_dir.path())).unwrap();

    let cases: Vec<(&str, &BuildConfig, MsixProfile)> = vec![
        ("yard-store", &yard_store, MsixProfile::Store),
        ("yard-sideload", &yard_sideload, MsixProfile::Sideload),
        ("file-types", &ft_product, MsixProfile::Store),
        ("escaping", &esc_product, MsixProfile::Store),
    ];

    for (label, product, profile) in cases {
        let xml = msix_manifest(product, profile)
            .unwrap_or_else(|e| panic!("{label}: manifest generation failed: {e}"));
        assert_well_formed_xml(&xml);
        let file = temp.path().join(format!("{label}.xml"));
        std::fs::write(&file, &xml).unwrap();
        let out = validate_with_xmllint(&xmllint, &file);
        assert!(
            out.status.success(),
            "{label}: xmllint rejected manifest:\n{}\n--- manifest ---\n{xml}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Negative control: corrupting Identity/@Name to < 3 chars must fail XSD validation.
    let valid_xml = msix_manifest(&yard_store, MsixProfile::Store).unwrap();
    assert_well_formed_xml(&valid_xml);
    let corrupt_xml = valid_xml.replace("vn.risotech.yard", "ab");
    let corrupt_file = temp.path().join("corrupt.xml");
    std::fs::write(&corrupt_file, corrupt_xml).unwrap();
    let out = validate_with_xmllint(&xmllint, &corrupt_file);
    assert!(
        !out.status.success(),
        "xmllint negative control must reject Identity/@Name=\"ab\""
    );
}

#[test]
fn pinned_schema_adapted_patterns_match_upstream_restrictions_with_xmllint() {
    let Some(xmllint) = find_xmllint() else {
        eprintln!(
            "skipping adapted MSIX schema pattern validation: xmllint is not installed on this host"
        );
        return;
    };

    let temp = tempdir();
    let types_schema = "AppxManifestTypes.xsd";
    std::fs::copy(
        schema_dir().join(types_schema),
        temp.path().join(types_schema),
    )
    .unwrap();
    let long_resource = format!("ms-resource:{}", "a".repeat(257));

    // Positive and negative cases for every adapted simpleType pattern in
    // `tests/msix-schemas/AppxManifestTypes.xsd` (see `msix-schemas/README.md`).
    let suites: Vec<(&str, Vec<&str>, Vec<&str>)> = vec![
        (
            "ST_Description",
            vec!["Yard desktop application", "A &amp; B (v1.0)"],
            vec!["line1&#10;line2", "tab&#9;here", "cr&#13;here"],
        ),
        (
            "ST_ResourceReference",
            vec!["ms-resource:DisplayName", "ms-resource:Resources/AppName"],
            vec![
                "ms-resource:",
                "foo ms-resource:App",
                long_resource.as_str(),
            ],
        ),
        (
            "ST_FileNameCharSet",
            vec!["Assets\\icon-50.png", "Lab.exe"],
            vec![
                "bad*name",
                "bad?name",
                "bad|name",
                "bad:name",
                "bad&#9;name",
                "bad&#10;name",
            ],
        ),
        (
            "ST_FileNameCharSet_2019",
            vec!["*", ".txt", "Assets\\icon-50.png"],
            vec!["bad?name", "bad|name", "bad:name", "bad&#10;name"],
        ),
        (
            "ST_FileNameCharSetAndColon",
            vec!["C:\\Program Files\\App.exe", "Assets\\icon-50.png"],
            vec![
                "C:\\bad*file",
                "C:\\bad?file",
                "C:\\bad|file",
                "C:\\bad&#9;file",
            ],
        ),
        (
            "ST_Parameters",
            vec![
                "&quot;%1&quot;",
                "%I",
                "%i",
                "%%I",
                "%%%I",
                "foo%%bar%Ibaz%%",
                "%1 %2 %%",
                "%",
            ],
            vec![
                "%%I%I",
                "%I%I",
                "%i%i",
                "%I%i",
                "%I foo %i",
                "%%I%%I",
                "%%%I%%%i",
                "a%%Ib%Ic",
                "foo&#10;bar",
            ],
        ),
        (
            "ST_WebAccountProviderUrl",
            vec![
                "https://login.example.com",
                "https://login.example.com:443/auth/v1.0_test?scope=openid",
            ],
            vec!["http://login.example.com", "https://bad host/path"],
        ),
        (
            "ST_MutableDirectoryTarget",
            vec!["$(AppData)\\MyApp\\Data", "$(App.Data)/MyApp/Data/"],
            vec![
                "AppData\\MyApp",
                "$(AppData)\\trailing.",
                "$(AppData)",
                "$(AppData)/a/b.",
            ],
        ),
    ];

    for (type_name, valid_values, invalid_values) in suites {
        let wrapper = temp.path().join(format!("{type_name}.xsd"));
        std::fs::write(
            &wrapper,
            format!(
                "<xs:schema xmlns:xs=\"http://www.w3.org/2001/XMLSchema\" \
                 xmlns:t=\"http://schemas.microsoft.com/appx/manifest/types\">\
                 <xs:import namespace=\"http://schemas.microsoft.com/appx/manifest/types\" \
                 schemaLocation=\"{}\"/>\
                 <xs:element name=\"p\" type=\"t:{type_name}\"/>\
                 </xs:schema>",
                types_schema
            ),
        )
        .unwrap();

        for (idx, value) in valid_values.iter().enumerate() {
            let xml_file = temp.path().join(format!("{type_name}-ok-{idx}.xml"));
            std::fs::write(&xml_file, format!("<p>{value}</p>")).unwrap();
            let out = Command::new(&xmllint)
                .args(["--noout", "--schema"])
                .arg(&wrapper)
                .arg(&xml_file)
                .output()
                .expect("xmllint should run");
            assert!(
                out.status.success(),
                "{type_name} should accept {value:?}:\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }

        for (idx, value) in invalid_values.iter().enumerate() {
            let xml_file = temp.path().join(format!("{type_name}-bad-{idx}.xml"));
            std::fs::write(&xml_file, format!("<p>{value}</p>")).unwrap();
            let out = Command::new(&xmllint)
                .args(["--noout", "--schema"])
                .arg(&wrapper)
                .arg(&xml_file)
                .output()
                .expect("xmllint should run");
            assert!(
                !out.status.success(),
                "{type_name} must reject {value:?}, but xmllint accepted it"
            );
        }
    }
}

#[test]
fn cli_parses_msix_flags_and_keeps_inno_as_default() {
    let default_cli = TestWindowsCli::try_parse_from(["bundle-windows"]).unwrap();
    assert_eq!(default_cli.args.format, WindowsFormat::Inno);
    assert_eq!(default_cli.args.msix_profile, None);
    assert!(!default_cli.args.manifest_only);
    assert_eq!(default_cli.args.arch, None);

    let store_cli = TestWindowsCli::try_parse_from([
        "bundle-windows",
        "--format",
        "msix",
        "--msix-profile",
        "store",
        "--manifest-only",
        "--arch",
        "x64",
        "--config",
        "fixture/product.toml",
        "--out",
        "dist-msix",
    ])
    .unwrap();
    assert_eq!(store_cli.args.format, WindowsFormat::Msix);
    assert_eq!(store_cli.args.msix_profile, Some(MsixProfile::Store));
    assert!(store_cli.args.manifest_only);
    assert_eq!(store_cli.args.arch.as_deref(), Some("x64"));
    assert_eq!(
        store_cli.args.config.as_deref(),
        Some(Path::new("fixture/product.toml"))
    );
    assert_eq!(store_cli.args.out.as_deref(), Some(Path::new("dist-msix")));

    let sideload_cli = TestWindowsCli::try_parse_from([
        "bundle-windows",
        "--format",
        "msix",
        "--msix-profile",
        "sideload",
        "--manifest-only",
        "--arch",
        "x64",
    ])
    .unwrap();
    assert_eq!(sideload_cli.args.format, WindowsFormat::Msix);
    assert_eq!(sideload_cli.args.msix_profile, Some(MsixProfile::Sideload));
    assert!(sideload_cli.args.manifest_only);
    assert_eq!(sideload_cli.args.arch.as_deref(), Some("x64"));
}

#[test]
fn manifest_only_writes_manifest_and_three_sized_logos_on_any_host_without_building() {
    let icon_rgba = [200, 40, 60, 255];

    for (system, profile, product_version) in [
        ("macos", MsixProfile::Store, "1.0.0"),
        ("linux", MsixProfile::Sideload, "0.1.0"),
        ("windows", MsixProfile::Store, "1.0.0"),
    ] {
        let temp = tempdir();
        let cfg_dir = temp.path().join("cfg");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        let cfg_path = basic_msix_fixture(&cfg_dir, product_version, None);
        let out = temp.path().join("out");

        let args = WindowsArgs {
            config: Some(cfg_path.clone()),
            out: Some(out.clone()),
            format: WindowsFormat::Msix,
            msix_profile: Some(profile),
            manifest_only: true,
            arch: Some("x64".into()),
            ..WindowsArgs::default()
        };
        let mut runner = FakeRunner::new(temp.path());
        let preview: MsixPreview = preview_msix(
            &args,
            &non_windows_host(system),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|e| panic!("preview_msix should succeed on {system}/{profile:?}: {e}"));

        assert_eq!(preview.manifest, out.join("AppxManifest.xml"));
        assert_eq!(preview.assets, out.join("Assets"));
        assert!(preview.manifest.is_file());
        assert!(preview.assets.is_dir());

        assert_no_cargo_build(&runner);
        assert!(
            !runner.commands.iter().any(|c| matches!(
                c.program.as_str(),
                "ISCC" | "tar" | "certutil" | "signtool" | "MakeAppx"
            )),
            "manifest-only must not invoke build/packaging tools: {:?}",
            runner.commands
        );

        let xml = std::fs::read_to_string(&preview.manifest)
            .expect("AppxManifest.xml must be written in --out");
        let product = yard_build_config::read(&cfg_path).unwrap();
        assert_eq!(xml, msix_manifest(&product, profile).unwrap());

        let doc = parse_well_formed_manifest(&xml);
        let root = doc.root_element();
        let props = child_ns(root, NS_FOUNDATION, "Properties").unwrap();
        let logo_50 = child_ns(props, NS_FOUNDATION, "Logo")
            .and_then(|n| n.text())
            .unwrap();
        let app = child_ns(
            child_ns(root, NS_FOUNDATION, "Applications").unwrap(),
            NS_FOUNDATION,
            "Application",
        )
        .unwrap();
        let visual = child_ns(app, NS_UAP, "VisualElements").unwrap();
        let logo_150 = visual.attribute("Square150x150Logo").unwrap();
        let logo_44 = visual.attribute("Square44x44Logo").unwrap();

        assert_png_size_and_color(&resolve_manifest_asset(&out, logo_50), (50, 50), icon_rgba);
        assert_png_size_and_color(
            &resolve_manifest_asset(&out, logo_150),
            (150, 150),
            icon_rgba,
        );
        assert_png_size_and_color(&resolve_manifest_asset(&out, logo_44), (44, 44), icon_rgba);

        // No leftover staging directories inside --out.
        for entry in std::fs::read_dir(&out).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                !name.starts_with(".bundle-"),
                "staging folder left behind in --out: {name}"
            );
        }
    }
}

#[test]
fn cli_routes_manifest_only_to_msix_preview_without_empty_digests() {
    let temp = tempdir();
    let cfg_dir = temp.path().join("cfg");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    let cfg_path = basic_msix_fixture(&cfg_dir, "1.0.0", None);
    let out = temp.path().join("out");
    let target = temp.path().join("target");

    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args([
            "bundle",
            "windows",
            "--format",
            "msix",
            "--msix-profile",
            "store",
            "--manifest-only",
            "--arch",
            "x64",
            "--config",
        ])
        .arg(&cfg_path)
        .arg("--out")
        .arg(&out)
        .env("XTASK_LIFECYCLE", "off")
        .env("CARGO_TARGET_DIR", &target)
        .output()
        .expect("xtask binary should run");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "CLI manifest-only preview should succeed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        !stdout.to_ascii_lowercase().contains("sha256"),
        "manifest-only CLI output must not print empty SHA-256 digests: {stdout}"
    );
    let manifest_path = out.join("AppxManifest.xml");
    let assets_path = out.join("Assets");
    assert!(manifest_path.is_file(), "manifest should be written");
    assert!(assets_path.is_dir(), "assets should be written");
    let cli_xml =
        std::fs::read_to_string(&manifest_path).expect("CLI-written manifest must be readable");
    assert_well_formed_xml(&cli_xml);
    assert!(
        stdout.contains(&manifest_path.display().to_string()),
        "CLI output should print manifest path: {stdout}"
    );
    assert!(
        stdout.contains(&assets_path.display().to_string()),
        "CLI output should print assets path: {stdout}"
    );
}

#[test]
fn msix_refusals_stop_before_building_and_leave_out_untouched() {
    let temp = tempdir();
    let cfg_dir = temp.path().join("cfg");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    let valid_cfg = basic_msix_fixture(&cfg_dir, "1.0.0", None);

    let bad_rev_dir = temp.path().join("cfg-rev");
    std::fs::create_dir_all(&bad_rev_dir).unwrap();
    let bad_rev_cfg = basic_msix_fixture(&bad_rev_dir, "1.0.0", Some("1.2.3.1"));

    let zero_major_dir = temp.path().join("cfg-zero-major");
    std::fs::create_dir_all(&zero_major_dir).unwrap();
    let zero_major_cfg = basic_msix_fixture(&zero_major_dir, "0.1.0", None);

    let zero_major_override_dir = temp.path().join("cfg-zero-major-override");
    std::fs::create_dir_all(&zero_major_override_dir).unwrap();
    let zero_major_override_cfg =
        basic_msix_fixture(&zero_major_override_dir, "1.0.0", Some("0.2.0.0"));

    let plain_cfg = under_test("plain");

    // Pre-populated --out must remain byte-for-byte unchanged on every refusal.
    let existing_out = temp.path().join("existing-out");
    std::fs::create_dir_all(&existing_out).unwrap();
    std::fs::write(existing_out.join("keep.txt"), b"untouched").unwrap();
    std::fs::write(existing_out.join("AppxManifest.xml"), b"previous-manifest").unwrap();
    let before = dir_snapshot(&existing_out);

    let preview_cases: Vec<(&str, WindowsArgs, WindowsHost)> = vec![
        (
            "msix without [release.windows.msix]",
            WindowsArgs {
                config: Some(plain_cfg.clone()),
                out: Some(existing_out.clone()),
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                manifest_only: true,
                arch: Some("x64".into()),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
        ),
        (
            "msix with --dev",
            WindowsArgs {
                config: Some(valid_cfg.clone()),
                out: Some(existing_out.clone()),
                dev: true,
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                manifest_only: true,
                arch: Some("x64".into()),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
        ),
        (
            "msix with --arch arm64",
            WindowsArgs {
                config: Some(valid_cfg.clone()),
                out: Some(existing_out.clone()),
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                manifest_only: true,
                arch: Some("arm64".into()),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
        ),
        (
            "msix with --arch x86",
            WindowsArgs {
                config: Some(valid_cfg.clone()),
                out: Some(existing_out.clone()),
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Sideload),
                manifest_only: true,
                arch: Some("x86".into()),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
        ),
        (
            "--format msix without --msix-profile",
            WindowsArgs {
                config: Some(valid_cfg.clone()),
                out: Some(existing_out.clone()),
                format: WindowsFormat::Msix,
                msix_profile: None,
                manifest_only: true,
                arch: Some("x64".into()),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
        ),
        (
            "msix store with non-zero revision version",
            WindowsArgs {
                config: Some(bad_rev_cfg.clone()),
                out: Some(existing_out.clone()),
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                manifest_only: true,
                arch: Some("x64".into()),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
        ),
        (
            "msix store with zero major product version",
            WindowsArgs {
                config: Some(zero_major_cfg.clone()),
                out: Some(existing_out.clone()),
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                manifest_only: true,
                arch: Some("x64".into()),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
        ),
        (
            "msix store with zero major version override",
            WindowsArgs {
                config: Some(zero_major_override_cfg.clone()),
                out: Some(existing_out.clone()),
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                manifest_only: true,
                arch: Some("x64".into()),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
        ),
    ];

    for (label, args, host) in preview_cases {
        let mut runner = FakeRunner::new(temp.path());
        let Err(err) = preview_msix(&args, &host, &Interrupt::default(), &mut runner) else {
            panic!("{label} must be refused");
        };
        assert!(
            err.is_refusal(),
            "{label} should fail as a refusal step, got {err:?}"
        );
        assert_no_cargo_build(&runner);
        assert_eq!(
            dir_snapshot(&existing_out),
            before,
            "{label} must leave --out untouched"
        );
    }

    // `bundle_windows` refuses `--msix-profile` without `--format msix`, and
    // refuses `--manifest-only` before doing anything, pointing to preview.
    let bundle_cases: Vec<(&str, WindowsArgs, WindowsHost, Option<&str>)> = vec![
        (
            "--msix-profile without --format msix",
            WindowsArgs {
                config: Some(plain_cfg.clone()),
                out: Some(existing_out.clone()),
                format: WindowsFormat::Inno,
                msix_profile: Some(MsixProfile::Store),
                ..WindowsArgs::default()
            },
            fake_windows_host(temp.path()),
            None,
        ),
        (
            "bundle_windows with --format msix --manifest-only",
            WindowsArgs {
                config: Some(valid_cfg.clone()),
                out: Some(existing_out.clone()),
                format: WindowsFormat::Msix,
                msix_profile: Some(MsixProfile::Store),
                manifest_only: true,
                arch: Some("x64".into()),
                ..WindowsArgs::default()
            },
            non_windows_host("macos"),
            Some("preview"),
        ),
        (
            "bundle_windows with --format inno --manifest-only",
            WindowsArgs {
                config: Some(plain_cfg.clone()),
                out: Some(existing_out.clone()),
                format: WindowsFormat::Inno,
                manifest_only: true,
                ..WindowsArgs::default()
            },
            fake_windows_host(temp.path()),
            None,
        ),
    ];

    for (label, args, host, expected_hint) in bundle_cases {
        let mut runner = FakeRunner::new(temp.path());
        let Err(err) = bundle_windows(
            &args,
            &host,
            &WindowsSecrets::default(),
            &Interrupt::default(),
            &mut runner,
        ) else {
            panic!("{label} must be refused");
        };
        assert!(
            err.is_refusal(),
            "{label} should fail as a refusal step, got {err:?}"
        );
        if let Some(hint) = expected_hint {
            assert!(
                err.reason.to_ascii_lowercase().contains(hint),
                "{label} refusal should point to {hint:?}: {err}"
            );
        }
        assert!(
            runner.commands.is_empty(),
            "{label} must refuse before running any command: {:?}",
            runner.commands
        );
        assert_eq!(
            dir_snapshot(&existing_out),
            before,
            "{label} must leave --out untouched"
        );
    }

    // A non-existent --out must not even be created on a refusal.
    let absent_out = temp.path().join("never-created");
    let mut runner = FakeRunner::new(temp.path());
    let _ = preview_msix(
        &WindowsArgs {
            config: Some(valid_cfg.clone()),
            out: Some(absent_out.clone()),
            format: WindowsFormat::Msix,
            msix_profile: Some(MsixProfile::Store),
            manifest_only: true,
            arch: Some("arm64".into()),
            ..WindowsArgs::default()
        },
        &non_windows_host("macos"),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap_err();
    assert!(!absent_out.exists(), "--out must not be created on refusal");

    // Pre-set interrupt leaves existing --out untouched.
    let interrupt = Interrupt::default();
    interrupt.set();
    let mut runner = FakeRunner::new(temp.path());
    let _ = preview_msix(
        &WindowsArgs {
            config: Some(valid_cfg),
            out: Some(existing_out.clone()),
            format: WindowsFormat::Msix,
            msix_profile: Some(MsixProfile::Store),
            manifest_only: true,
            arch: Some("x64".into()),
            ..WindowsArgs::default()
        },
        &non_windows_host("macos"),
        &interrupt,
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(
        dir_snapshot(&existing_out),
        before,
        "interrupted run must leave --out untouched"
    );
}

#[test]
fn inno_and_zip_remain_the_default_windows_bundle_format() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let args = WindowsArgs {
        config: Some(under_test("plain")),
        out: Some(out.clone()),
        ..WindowsArgs::default()
    };
    let mut runner = FakeRunner::new(temp.path());
    let bundled = bundle_windows(
        &args,
        &fake_windows_host(temp.path()),
        &WindowsSecrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .expect("default bundle windows must still produce Inno setup and ZIP");

    assert!(bundled.installer.0.is_file());
    assert!(bundled.zip.0.is_file());
    assert!(!out.join("AppxManifest.xml").exists());
}
