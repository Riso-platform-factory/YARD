#![cfg(feature = "dev")]
//! Acceptance tests for `linux-flatpak` part A (YARD #39): Linux desktop
//! entry metadata (`Comment`, `Categories`, `StartupWMClass`, specification
//! escaping), AppStream metainfo generation (`share/metainfo/<id>.metainfo.xml`),
//! mismatched-metainfo refusal, byte-identical stability across runs, and
//! `desktop-file-validate` / `appstreamcli validate --no-net` checks when those
//! tools are installed.
//!
//! Seams required by these tests:
//! - In `yard_build_config`:
//!   - `yard_build_config::LinuxRelease` (`#[derive(Debug, Clone, PartialEq, Eq, Default)]`)
//!     with public fields:
//!     - `pub comment: Option<String>`
//!     - `pub categories: Vec<String>`
//!     - `pub metainfo: Option<PathBuf>`
//!   - `yard_build_config::BuildConfig::linux: LinuxRelease`
//! - In `xtask`:
//!   - `xtask::desktop_entry(product: &yard_build_config::BuildConfig) -> String`
//!     (re-exporting the existing `desktop_entry` renderer in
//!     `tooling/xtask/src/dev/bundle/linux.rs` so Desktop Entry Specification
//!     escaping of `\n`, `\r`, and `;` in list values can be verified directly
//!     alongside full `bundle_linux` runs).
//!   - All packaging, layout, `install.sh`, and metainfo behaviour is exercised
//!     through `xtask::bundle_linux` with `support::FakeRunner`.

#[allow(dead_code)]
mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use support::{FakeRunner, tempdir, under_test};
use xtask::{Failure, Interrupt, LinuxArgs, LinuxBundled, bundle_linux, desktop_entry};

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

fn options(config: &Path, out: &Path) -> LinuxArgs {
    LinuxArgs {
        config: Some(config.to_owned()),
        out: Some(out.to_owned()),
        ..LinuxArgs::default()
    }
}

fn bundle(options: &LinuxArgs, runner: &mut FakeRunner) -> Result<LinuxBundled, Failure> {
    bundle_linux(options, "linux", &Interrupt::default(), runner)
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn mode(_: &Path) -> u32 {
    0
}

fn toml_basic_string(value: &str) -> String {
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

/// Writes `<folder>/product.toml` (with `plain`'s icon) plus any extra TOML
/// sections.
fn write_config(
    folder: &Path,
    name: &str,
    version: &str,
    identifier: &str,
    scheme: &str,
    extra: &str,
) -> PathBuf {
    std::fs::copy(
        under_test("plain").with_file_name("icon.png"),
        folder.join("icon.png"),
    )
    .unwrap();
    let path = folder.join("product.toml");
    std::fs::write(
        &path,
        format!(
            "name = {}\n\
             version = {}\n\
             identifier = {}\n\
             url_scheme = {}\n\
             icon = \"icon.png\"\n\
             {extra}",
            toml_basic_string(name),
            toml_basic_string(version),
            toml_basic_string(identifier),
            toml_basic_string(scheme),
        ),
    )
    .unwrap();
    path
}

/// Parses a `.desktop` file into its key/value map, asserting the
/// `[Desktop Entry]` group header, trailing newline, valid `Key=Value` lines,
/// and no duplicate keys.
fn parse_desktop_entry(text: &str) -> BTreeMap<String, String> {
    assert!(
        text.ends_with('\n'),
        "desktop entry should end with a newline:\n{text}"
    );
    let mut lines = text.lines();
    assert_eq!(
        lines.next(),
        Some("[Desktop Entry]"),
        "desktop entry must start with [Desktop Entry]:\n{text}"
    );
    let mut map = BTreeMap::new();
    for line in lines {
        assert!(!line.is_empty(), "unexpected blank line:\n{text}");
        let (key, value) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("expected Key=Value line, got {line:?}:\n{text}"));
        assert!(
            map.insert(key.to_owned(), value.to_owned()).is_none(),
            "duplicate desktop entry key {key:?}:\n{text}"
        );
    }
    map
}

fn find_on_path(program: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(program);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Template omitting product-derived elements (`<id>`, `<name>`, `<launchable>`,
/// `<releases>`) while holding all application-authored metadata.
const TEMPLATE_OMITTING_PRODUCT_FIELDS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<component type="desktop-application">
  <metadata_license>CC0-1.0</metadata_license>
  <project_license>MIT</project_license>
  <summary>Fast workspace for structured notes</summary>
  <description>
    <p>Organize technical notes, links, and diagrams in one fast desktop workspace.</p>
  </description>
  <url type="homepage">https://yardtest.org/lab</url>
  <developer id="org.yardtest">
    <name>Yard Test</name>
  </developer>
  <screenshots>
    <screenshot type="default">
      <caption>Main workspace view</caption>
      <image type="source" width="1280" height="720">https://yardtest.org/lab/main.png</image>
    </screenshot>
  </screenshots>
  <content_rating type="oars-1.1"/>
</component>
"#;

/// Full template with matching `<id>`, placeholder `<name>` and `<launchable>`,
/// and a dated `<release>` whose version is updated from `product.toml`.
const TEMPLATE_WITH_EXISTING_FIELDS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<component type="desktop-application">
  <id>org.yardtest.lab</id>
  <metadata_license>CC0-1.0</metadata_license>
  <project_license>MIT</project_license>
  <name>Placeholder Template Name</name>
  <summary>Fast workspace for structured notes</summary>
  <description>
    <p>Organize technical notes, links, and diagrams in one fast desktop workspace.</p>
  </description>
  <launchable type="desktop-id">placeholder.desktop</launchable>
  <url type="homepage">https://yardtest.org/lab</url>
  <developer id="org.yardtest">
    <name>Yard Test</name>
  </developer>
  <screenshots>
    <screenshot type="default">
      <caption>Main workspace view</caption>
      <image type="source" width="1280" height="720">https://yardtest.org/lab/main.png</image>
    </screenshot>
  </screenshots>
  <content_rating type="oars-1.1"/>
  <releases>
    <release version="0.0.1" date="2026-01-01">
      <description>
        <p>Initial release.</p>
      </description>
    </release>
  </releases>
</component>
"#;

fn direct_children<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    tag: &str,
) -> Vec<roxmltree::Node<'a, 'input>> {
    node.children()
        .filter(|child| child.is_element() && child.tag_name().name() == tag)
        .collect()
}

fn assert_metainfo_fields(
    xml: &str,
    expected_id: &str,
    expected_name: &str,
    expected_version: &str,
    expected_release_date: Option<&str>,
) {
    let doc = roxmltree::Document::parse(xml)
        .unwrap_or_else(|err| panic!("metainfo must be valid XML: {err}\n{xml}"));
    let root = doc.root_element();
    assert_eq!(root.tag_name().name(), "component", "{xml}");
    assert_eq!(root.attribute("type"), Some("desktop-application"), "{xml}");

    let ids = direct_children(root, "id");
    assert_eq!(ids.len(), 1, "expected exactly one <id>:\n{xml}");
    assert_eq!(ids[0].text(), Some(expected_id), "{xml}");

    let names: Vec<_> = direct_children(root, "name")
        .into_iter()
        .filter(|n| n.attribute((XML_NS, "lang")).is_none())
        .collect();
    assert_eq!(
        names.len(),
        1,
        "expected exactly one unlocalized direct <name>:\n{xml}"
    );
    assert_eq!(names[0].text(), Some(expected_name), "{xml}");

    let launchables: Vec<_> = direct_children(root, "launchable")
        .into_iter()
        .filter(|n| n.attribute("type") == Some("desktop-id"))
        .collect();
    assert_eq!(
        launchables.len(),
        1,
        "expected exactly one <launchable type=\"desktop-id\">:\n{xml}"
    );
    assert_eq!(
        launchables[0].text(),
        Some(format!("{expected_id}.desktop").as_str()),
        "{xml}"
    );

    let releases_nodes = direct_children(root, "releases");
    assert_eq!(releases_nodes.len(), 1, "expected one <releases>:\n{xml}");
    let releases = direct_children(releases_nodes[0], "release");
    assert!(
        !releases.is_empty(),
        "expected at least one <release>:\n{xml}"
    );
    assert_eq!(
        releases[0].attribute("version"),
        Some(expected_version),
        "first <release> version must match product.version:\n{xml}"
    );
    if let Some(date) = expected_release_date {
        assert_eq!(
            releases[0].attribute("date"),
            Some(date),
            "existing release date must be preserved:\n{xml}"
        );
    }

    // Template-authored metadata must be preserved intact.
    assert_eq!(
        direct_children(root, "metadata_license")
            .first()
            .and_then(|n| n.text()),
        Some("CC0-1.0"),
        "{xml}"
    );
    assert_eq!(
        direct_children(root, "project_license")
            .first()
            .and_then(|n| n.text()),
        Some("MIT"),
        "{xml}"
    );
    assert_eq!(
        direct_children(root, "summary")
            .first()
            .and_then(|n| n.text()),
        Some("Fast workspace for structured notes"),
        "{xml}"
    );
    let desc = direct_children(root, "description");
    assert_eq!(desc.len(), 1, "{xml}");
    assert_eq!(
        direct_children(desc[0], "p").first().and_then(|n| n.text()),
        Some("Organize technical notes, links, and diagrams in one fast desktop workspace."),
        "{xml}"
    );
    let urls: Vec<_> = direct_children(root, "url")
        .into_iter()
        .filter(|n| n.attribute("type") == Some("homepage"))
        .collect();
    assert_eq!(urls.len(), 1, "{xml}");
    assert_eq!(urls[0].text(), Some("https://yardtest.org/lab"), "{xml}");

    // `<developer><name>` must NOT be clobbered when `<component><name>` is filled.
    let devs = direct_children(root, "developer");
    assert_eq!(devs.len(), 1, "{xml}");
    assert_eq!(devs[0].attribute("id"), Some("org.yardtest"), "{xml}");
    assert_eq!(
        direct_children(devs[0], "name")
            .first()
            .and_then(|n| n.text()),
        Some("Yard Test"),
        "developer <name> must remain untouched:\n{xml}"
    );

    let screenshots = direct_children(root, "screenshots");
    assert_eq!(screenshots.len(), 1, "{xml}");
    let shots = direct_children(screenshots[0], "screenshot");
    assert_eq!(shots.len(), 1, "{xml}");
    assert_eq!(shots[0].attribute("type"), Some("default"), "{xml}");
    assert_eq!(
        direct_children(shots[0], "caption")
            .first()
            .and_then(|n| n.text()),
        Some("Main workspace view"),
        "{xml}"
    );
    assert_eq!(
        direct_children(shots[0], "image")
            .first()
            .and_then(|n| n.text()),
        Some("https://yardtest.org/lab/main.png"),
        "{xml}"
    );

    let ratings = direct_children(root, "content_rating");
    assert_eq!(ratings.len(), 1, "{xml}");
    assert_eq!(ratings[0].attribute("type"), Some("oars-1.1"), "{xml}");
}

#[test]
fn minimal_config_sets_startup_wm_class_and_omits_optional_metadata() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let config = under_test("plain");
    let mut runner = FakeRunner::new(temp.path());
    let bundled = bundle(&options(&config, &out), &mut runner).unwrap();

    let desktop_path = bundled.app.join("share/applications/test.yard.lab.desktop");
    let desktop_text = std::fs::read_to_string(&desktop_path).unwrap();
    let fields = parse_desktop_entry(&desktop_text);

    assert_eq!(fields.get("Version").map(String::as_str), Some("1.0"));
    assert_eq!(fields.get("Type").map(String::as_str), Some("Application"));
    assert_eq!(fields.get("Name").map(String::as_str), Some("Lab"));
    assert_eq!(fields.get("Exec").map(String::as_str), Some("lab %U"));
    assert_eq!(fields.get("TryExec").map(String::as_str), Some("lab"));
    assert_eq!(
        fields.get("Icon").map(String::as_str),
        Some("test.yard.lab")
    );
    assert_eq!(
        fields.get("StartupNotify").map(String::as_str),
        Some("true")
    );
    assert_eq!(
        fields.get("StartupWMClass").map(String::as_str),
        Some("test.yard.lab"),
        "StartupWMClass must always be set to product.identifier:\n{desktop_text}"
    );
    assert_eq!(
        fields.get("MimeType").map(String::as_str),
        Some("x-scheme-handler/yardlab;")
    );
    assert!(
        !fields.contains_key("Comment"),
        "Comment must be omitted when unset:\n{desktop_text}"
    );
    assert!(
        !fields.contains_key("Categories"),
        "Categories must be omitted when unset:\n{desktop_text}"
    );

    assert!(
        !bundled.app.join("share/metainfo").exists(),
        "no share/metainfo directory or file should be written when metainfo is absent"
    );

    let install = std::fs::read_to_string(bundled.app.join("install.sh")).unwrap();
    assert!(
        install
            .lines()
            .any(|line| line == "    printf '%s\\n' 'StartupWMClass=test.yard.lab'"),
        "install.sh must write StartupWMClass:\n{install}"
    );
    assert!(
        !install.contains("Comment=") && !install.contains("Categories="),
        "install.sh must not emit Comment or Categories when unset:\n{install}"
    );
}

#[test]
fn full_config_writes_comment_categories_startup_wm_class_and_metainfo_from_minimal_template() {
    let temp = tempdir();
    let cfg_dir = temp.path().join("product");
    std::fs::create_dir_all(cfg_dir.join("meta")).unwrap();
    std::fs::write(
        cfg_dir.join("meta/app.metainfo.xml"),
        TEMPLATE_OMITTING_PRODUCT_FIELDS,
    )
    .unwrap();
    let config = write_config(
        &cfg_dir,
        "Lab",
        "1.4.2",
        "org.yardtest.lab",
        "yardlab",
        "[[file_types]]\n\
         name = \"Lab Notes\"\n\
         extensions = [\"labnote\"]\n\
         mime_type = \"application/x-labnote\"\n\
         \n\
         [release.linux]\n\
         comment = \"Edit and organize structured notes\"\n\
         categories = [\"Utility\", \"TextEditor\"]\n\
         metainfo = \"meta/app.metainfo.xml\"\n",
    );

    let out = temp.path().join("out");
    let bundled = bundle(&options(&config, &out), &mut FakeRunner::new(temp.path())).unwrap();

    let desktop_path = bundled
        .app
        .join("share/applications/org.yardtest.lab.desktop");
    let desktop_text = std::fs::read_to_string(&desktop_path).unwrap();
    let fields = parse_desktop_entry(&desktop_text);
    assert_eq!(
        fields.get("Comment").map(String::as_str),
        Some("Edit and organize structured notes")
    );
    assert_eq!(
        fields.get("Categories").map(String::as_str),
        Some("Utility;TextEditor;")
    );
    assert_eq!(
        fields.get("StartupWMClass").map(String::as_str),
        Some("org.yardtest.lab")
    );
    assert_eq!(
        fields.get("MimeType").map(String::as_str),
        Some("x-scheme-handler/yardlab;application/x-labnote;")
    );

    let metainfo_path = bundled
        .app
        .join("share/metainfo/org.yardtest.lab.metainfo.xml");
    assert!(
        metainfo_path.is_file(),
        "expected metainfo at {}",
        metainfo_path.display()
    );
    let expected_mode = if cfg!(unix) { 0o644 } else { 0 };
    assert_eq!(mode(&metainfo_path), expected_mode);
    let metainfo_xml = std::fs::read_to_string(&metainfo_path).unwrap();
    assert_metainfo_fields(&metainfo_xml, "org.yardtest.lab", "Lab", "1.4.2", None);

    let install = std::fs::read_to_string(bundled.app.join("install.sh")).unwrap();
    for expected in [
        "    printf '%s\\n' 'Comment=Edit and organize structured notes'",
        "    printf '%s\\n' 'Categories=Utility;TextEditor;'",
        "    printf '%s\\n' 'StartupWMClass=org.yardtest.lab'",
    ] {
        assert!(
            install.lines().any(|line| line == expected),
            "install.sh missing {expected:?}:\n{install}"
        );
    }
}

#[test]
fn metainfo_template_with_existing_matching_id_and_release_updates_product_fields_with_xml_escaping()
 {
    let temp = tempdir();
    let cfg_dir = temp.path().join("product");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(
        cfg_dir.join("org.yardtest.lab.metainfo.xml"),
        TEMPLATE_WITH_EXISTING_FIELDS,
    )
    .unwrap();
    let config = write_config(
        &cfg_dir,
        "Lab & Notes <Pro>",
        "2.3.0",
        "org.yardtest.lab",
        "yardlab",
        "[release.linux]\n\
         comment = \"Structured notes & sketches\"\n\
         categories = [\"Development\", \"IDE\"]\n\
         metainfo = \"org.yardtest.lab.metainfo.xml\"\n",
    );

    let out = temp.path().join("out");
    let bundled = bundle(&options(&config, &out), &mut FakeRunner::new(temp.path())).unwrap();

    let metainfo_path = bundled
        .app
        .join("share/metainfo/org.yardtest.lab.metainfo.xml");
    let metainfo_xml = std::fs::read_to_string(&metainfo_path).unwrap();
    assert_metainfo_fields(
        &metainfo_xml,
        "org.yardtest.lab",
        "Lab & Notes <Pro>",
        "2.3.0",
        Some("2026-01-01"),
    );

    // Release description from the template should also remain intact.
    let doc = roxmltree::Document::parse(&metainfo_xml).unwrap();
    let releases = direct_children(doc.root_element(), "releases")[0];
    let first_release = direct_children(releases, "release")[0];
    let rel_desc = direct_children(first_release, "description");
    assert_eq!(rel_desc.len(), 1, "{metainfo_xml}");
    assert_eq!(
        direct_children(rel_desc[0], "p")
            .first()
            .and_then(|n| n.text()),
        Some("Initial release."),
        "{metainfo_xml}"
    );
}

fn assert_mixed_cdata_replacement_and_preserved_markup(
    template: &str,
    forbidden_old_tokens: &[&str],
    expected_comments: &[&str],
    expected_lang: (&str, &str),
    expected_urgency: &str,
) {
    let temp = tempdir();
    let cfg_dir = temp.path().join("product");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(cfg_dir.join("org.yardtest.lab.metainfo.xml"), template).unwrap();
    let config = write_config(
        &cfg_dir,
        "New Name",
        "2.4.0",
        "org.yardtest.lab",
        "yardlab",
        "[release.linux]\n\
         comment = \"Structured notes\"\n\
         categories = [\"Utility\", \"TextEditor\"]\n\
         metainfo = \"org.yardtest.lab.metainfo.xml\"\n",
    );

    let out = temp.path().join("out");
    let bundled = bundle(&options(&config, &out), &mut FakeRunner::new(temp.path())).unwrap();
    let metainfo_xml = std::fs::read_to_string(
        bundled
            .app
            .join("share/metainfo/org.yardtest.lab.metainfo.xml"),
    )
    .unwrap();

    assert_metainfo_fields(
        &metainfo_xml,
        "org.yardtest.lab",
        "New Name",
        "2.4.0",
        Some("2026-01-01"),
    );

    for token in forbidden_old_tokens {
        assert!(
            !metainfo_xml.contains(token),
            "rendered metainfo must not retain old template token {token:?}:\n{metainfo_xml}"
        );
    }

    let doc = roxmltree::Document::parse(&metainfo_xml).unwrap();
    let root = doc.root_element();

    // Verify each replaced product field has only its exact text value.
    for (label, node, expected) in [
        ("id", direct_children(root, "id")[0], "org.yardtest.lab"),
        (
            "name",
            direct_children(root, "name")
                .into_iter()
                .find(|n| n.attribute((XML_NS, "lang")).is_none())
                .unwrap(),
            "New Name",
        ),
        (
            "launchable",
            direct_children(root, "launchable")
                .into_iter()
                .find(|n| n.attribute("type") == Some("desktop-id"))
                .unwrap(),
            "org.yardtest.lab.desktop",
        ),
    ] {
        assert!(
            node.children().all(|child| child.is_text()),
            "{label} should contain only text:\n{metainfo_xml}"
        );
        let combined: String = node.children().filter_map(|child| child.text()).collect();
        assert_eq!(
            combined, expected,
            "{label} must equal the exact product value:\n{metainfo_xml}"
        );
    }

    // Author comments on other elements and at top level must be preserved.
    let comments: Vec<&str> = doc
        .descendants()
        .filter(|node| node.is_comment())
        .filter_map(|node| node.text())
        .collect();
    for expected_comment in expected_comments {
        assert!(
            comments.contains(expected_comment),
            "author comment {expected_comment:?} must be preserved; saw {comments:?}\n{metainfo_xml}"
        );
    }

    // Author attributes on other elements must be preserved.
    assert_eq!(
        root.attribute("date_eol"),
        Some("2030-01-01"),
        "component date_eol attribute must be preserved:\n{metainfo_xml}"
    );
    let localized_name = direct_children(root, "name")
        .into_iter()
        .find(|n| n.attribute((XML_NS, "lang")) == Some(expected_lang.0));
    assert_eq!(
        localized_name.and_then(|n| n.text()),
        Some(expected_lang.1),
        "localized <name xml:lang={:?}> must be preserved untouched:\n{metainfo_xml}",
        expected_lang.0
    );
    let localized_summary = direct_children(root, "summary")
        .into_iter()
        .find(|n| n.attribute((XML_NS, "lang")) == Some("fr"));
    assert_eq!(
        localized_summary.and_then(|n| n.text()),
        Some("Espace de travail rapide"),
        "localized <summary xml:lang=\"fr\"> must be preserved:\n{metainfo_xml}"
    );
    let screenshot = direct_children(direct_children(root, "screenshots")[0], "screenshot")[0];
    let image = direct_children(screenshot, "image")[0];
    assert_eq!(image.attribute("type"), Some("source"), "{metainfo_xml}");
    assert_eq!(image.attribute("width"), Some("1280"), "{metainfo_xml}");
    assert_eq!(image.attribute("height"), Some("720"), "{metainfo_xml}");
    let first_release = direct_children(direct_children(root, "releases")[0], "release")[0];
    assert_eq!(
        first_release.attribute("urgency"),
        Some(expected_urgency),
        "release urgency attribute must be preserved:\n{metainfo_xml}"
    );
}

#[test]
fn metainfo_text_then_cdata_in_id_name_and_launchable_is_replaced_cleanly() {
    let template = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- Top-level author comment -->
<component type="desktop-application" date_eol="2030-01-01">
  <!-- Inside component comment -->
  <id>org.yardtest<![CDATA[.lab]]></id>
  <metadata_license>CC0-1.0</metadata_license>
  <project_license>MIT</project_license>
  <name>Old<![CDATA[ suffix]]></name>
  <name xml:lang="fr">Labo</name>
  <summary>Fast workspace for structured notes</summary>
  <summary xml:lang="fr">Espace de travail rapide</summary>
  <description>
    <!-- Author description comment -->
    <p>Organize technical notes, links, and diagrams in one fast desktop workspace.</p>
  </description>
  <launchable type="desktop-id">old.launchable<![CDATA[.desktop]]></launchable>
  <url type="homepage">https://yardtest.org/lab</url>
  <developer id="org.yardtest">
    <name>Yard Test</name>
  </developer>
  <screenshots>
    <screenshot type="default">
      <caption>Main workspace view</caption>
      <image type="source" width="1280" height="720">https://yardtest.org/lab/main.png</image>
    </screenshot>
  </screenshots>
  <content_rating type="oars-1.1"/>
  <releases>
    <!-- Release notes comment -->
    <release version="0.0.1" date="2026-01-01" urgency="low">
      <description>
        <p>Initial release.</p>
      </description>
    </release>
  </releases>
</component>
"#;
    assert_mixed_cdata_replacement_and_preserved_markup(
        template,
        &["Old", "suffix", "old.launchable"],
        &[
            " Top-level author comment ",
            " Inside component comment ",
            " Author description comment ",
            " Release notes comment ",
        ],
        ("fr", "Labo"),
        "low",
    );
}

#[test]
fn metainfo_cdata_then_text_in_id_name_and_launchable_is_replaced_cleanly() {
    let template = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- Reverse-order author comment -->
<component type="desktop-application" date_eol="2030-01-01">
  <!-- Keep this component comment -->
  <id><![CDATA[org.yardtest]]>.lab</id>
  <metadata_license>CC0-1.0</metadata_license>
  <project_license>MIT</project_license>
  <name><![CDATA[prefix ]]>Old</name>
  <name xml:lang="de">Labor</name>
  <summary>Fast workspace for structured notes</summary>
  <summary xml:lang="fr">Espace de travail rapide</summary>
  <description>
    <!-- Author description comment -->
    <p>Organize technical notes, links, and diagrams in one fast desktop workspace.</p>
  </description>
  <launchable type="desktop-id"><![CDATA[old.prefix]]>.desktop</launchable>
  <url type="homepage">https://yardtest.org/lab</url>
  <developer id="org.yardtest">
    <name>Yard Test</name>
  </developer>
  <screenshots>
    <screenshot type="default">
      <caption>Main workspace view</caption>
      <image type="source" width="1280" height="720">https://yardtest.org/lab/main.png</image>
    </screenshot>
  </screenshots>
  <content_rating type="oars-1.1"/>
  <releases>
    <!-- Release notes comment -->
    <release version="0.0.1" date="2026-01-01" urgency="medium">
      <description>
        <p>Initial release.</p>
      </description>
    </release>
  </releases>
</component>
"#;
    assert_mixed_cdata_replacement_and_preserved_markup(
        template,
        &["prefix", "Old", "old.prefix"],
        &[
            " Reverse-order author comment ",
            " Keep this component comment ",
            " Author description comment ",
            " Release notes comment ",
        ],
        ("de", "Labor"),
        "medium",
    );
}

#[test]
fn mismatched_and_malformed_metainfo_templates_are_refused_naming_the_field() {
    let mismatched_id = r#"<?xml version="1.0" encoding="UTF-8"?>
<component type="desktop-application">
  <id>org.other.wrong</id>
  <metadata_license>CC0-1.0</metadata_license>
  <project_license>MIT</project_license>
  <summary>Wrong id template</summary>
  <description><p>Mismatch test.</p></description>
</component>
"#;
    let case_mismatched_id = r#"<?xml version="1.0" encoding="UTF-8"?>
<component type="desktop-application">
  <id>org.yardtest.Lab</id>
  <metadata_license>CC0-1.0</metadata_license>
  <project_license>MIT</project_license>
  <summary>Case mismatch template</summary>
  <description><p>Mismatch test.</p></description>
</component>
"#;
    let malformed_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<component type="desktop-application">
  <id>org.yardtest.lab</id>
  <summary>Unclosed tag
</component>
"#;
    let wrong_root = r#"<?xml version="1.0" encoding="UTF-8"?>
<not-a-component/>
"#;
    let wrong_type = r#"<?xml version="1.0" encoding="UTF-8"?>
<component type="addon">
  <id>org.yardtest.lab</id>
  <summary>Not a desktop application</summary>
</component>
"#;

    for (label, xml) in [
        ("contradicting-id", mismatched_id),
        ("case-mismatched-id", case_mismatched_id),
        ("malformed-xml", malformed_xml),
        ("wrong-root", wrong_root),
        ("wrong-component-type", wrong_type),
    ] {
        let temp = tempdir();
        let cfg_dir = temp.path().join("product");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join("app.metainfo.xml"), xml).unwrap();
        let config = write_config(
            &cfg_dir,
            "Lab",
            "0.1.0",
            "org.yardtest.lab",
            "yardlab",
            "[release.linux]\nmetainfo = \"app.metainfo.xml\"\n",
        );

        let out = temp.path().join("out");
        let mut runner = FakeRunner::new(temp.path());
        let failure = bundle(&options(&config, &out), &mut runner)
            .expect_err(&format!("{label}: invalid/mismatched metainfo must fail"));

        assert!(
            failure.is_refusal(),
            "{label}: should be a refusal, got {failure:?}"
        );
        assert!(
            failure.reason.contains("`release.linux.metainfo`"),
            "{label}: refusal should name `release.linux.metainfo`: {failure}"
        );
        assert!(
            !runner.programs().contains(&"tar")
                && !runner.commands.iter().any(|cmd| cmd.program == "cargo"
                    && cmd.args.first().map(String::as_str) == Some("build")),
            "{label}: refusal must happen before building or archiving: {:?}",
            runner.commands
        );
        assert!(
            !out.exists(),
            "{label}: refused run must not create output directory"
        );
    }
}

#[test]
fn desktop_entry_escapes_name_comment_and_list_values_per_spec() {
    // 1. End-to-end through `bundle_linux` with a name and comment that need
    //    leading/trailing space, backslash, and tab escaping (and literal `;`
    //    in Comment, which is a localestring rather than a list).
    let temp = tempdir();
    let cfg_dir = temp.path().join("product");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    let raw_name = " Lab\\Notes\tPro ";
    let raw_comment = " Fast\\clean\tnotes; ready ";
    let config = write_config(
        &cfg_dir,
        raw_name,
        "0.1.0",
        "org.yardtest.escaped",
        "yardescaped",
        &format!(
            "[release.linux]\n\
             comment = {}\n\
             categories = [\"Utility\", \"TextEditor\"]\n",
            toml_basic_string(raw_comment),
        ),
    );
    let out = temp.path().join("out");
    let bundled = bundle(&options(&config, &out), &mut FakeRunner::new(temp.path())).unwrap();

    let desktop_text = std::fs::read_to_string(
        bundled
            .app
            .join("share/applications/org.yardtest.escaped.desktop"),
    )
    .unwrap();
    let fields = parse_desktop_entry(&desktop_text);
    assert_eq!(
        fields.get("Name").map(String::as_str),
        Some(r"\sLab\\Notes\tPro\s"),
        "{desktop_text}"
    );
    assert_eq!(
        fields.get("Comment").map(String::as_str),
        Some(r"\sFast\\clean\tnotes; ready\s"),
        "{desktop_text}"
    );
    assert_eq!(
        fields.get("Categories").map(String::as_str),
        Some("Utility;TextEditor;"),
        "{desktop_text}"
    );
    assert_eq!(
        fields.get("StartupWMClass").map(String::as_str),
        Some("org.yardtest.escaped"),
        "{desktop_text}"
    );

    let install = std::fs::read_to_string(bundled.app.join("install.sh")).unwrap();
    for expected in [
        r"    printf '%s\n' 'Name=\sLab\\Notes\tPro\s'",
        r"    printf '%s\n' 'Comment=\sFast\\clean\tnotes; ready\s'",
        "    printf '%s\\n' 'Categories=Utility;TextEditor;'",
        "    printf '%s\\n' 'StartupWMClass=org.yardtest.escaped'",
    ] {
        assert!(
            install.lines().any(|line| line == expected),
            "install.sh missing escaped line {expected:?}:\n{install}"
        );
    }

    // 2. Direct seam check through `xtask::desktop_entry` covering `\n`, `\r`,
    //    `\t`, `\\`, leading/trailing `\s`, and `\;` inside list values
    //    (`Categories` and `MimeType`).
    let synthetic = yard_build_config::BuildConfig {
        name: " A\\B\nC\rD\tE ".into(),
        version: "0.1.0".into(),
        identifier: "org.yardtest.spec".into(),
        url_scheme: "yardtest".into(),
        file_types: vec![yard_build_config::FileType {
            name: "Spec Doc".into(),
            extensions: vec!["specdoc".into()],
            mime_type: "application/x-a;b".into(),
            role: yard_build_config::FileRole::Editor,
            rank: yard_build_config::FileRank::Default,
        }],
        icon: PathBuf::from("icon.png"),
        update_url: None,
        macos: Default::default(),
        windows: Default::default(),
        linux: yard_build_config::LinuxRelease {
            network: false,
            license: None,
            license_file: None,
            description: None,
            maintainer: None,
            comment: Some(" One\\Two\nThree\rFour\tFive; six ".into()),
            categories: vec!["Utility".into(), "A;B\\C\tD\nE\rF".into()],
            metainfo: None,
        },
        permissions: Default::default(),
    };
    let rendered = desktop_entry(&synthetic);
    let rendered_fields = parse_desktop_entry(&rendered);
    assert_eq!(
        rendered_fields.get("Name").map(String::as_str),
        Some(r"\sA\\B\nC\rD\tE\s"),
        "{rendered}"
    );
    assert_eq!(
        rendered_fields.get("Comment").map(String::as_str),
        Some(r"\sOne\\Two\nThree\rFour\tFive; six\s"),
        "{rendered}"
    );
    assert_eq!(
        rendered_fields.get("Categories").map(String::as_str),
        Some(r"Utility;A\;B\\C\tD\nE\rF;"),
        "{rendered}"
    );
    assert_eq!(
        rendered_fields.get("MimeType").map(String::as_str),
        Some(r"x-scheme-handler/yardtest;application/x-a\;b;"),
        "{rendered}"
    );
    assert_eq!(
        rendered_fields.get("StartupWMClass").map(String::as_str),
        Some("org.yardtest.spec"),
        "{rendered}"
    );
}

#[test]
fn two_runs_with_same_input_produce_byte_identical_desktop_entry_and_metainfo() {
    let temp = tempdir();
    let cfg_dir = temp.path().join("product");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(
        cfg_dir.join("org.yardtest.lab.metainfo.xml"),
        TEMPLATE_WITH_EXISTING_FIELDS,
    )
    .unwrap();
    let config = write_config(
        &cfg_dir,
        "Lab",
        "1.2.3",
        "org.yardtest.lab",
        "yardlab",
        "[[file_types]]\n\
         name = \"Lab Notes\"\n\
         extensions = [\"labnote\"]\n\
         mime_type = \"application/x-labnote\"\n\
         \n\
         [release.linux]\n\
         comment = \"Edit and organize structured notes\"\n\
         categories = [\"Utility\", \"TextEditor\"]\n\
         metainfo = \"org.yardtest.lab.metainfo.xml\"\n",
    );

    let out_a = temp.path().join("out-a");
    let out_b = temp.path().join("out-b");
    let first = bundle(&options(&config, &out_a), &mut FakeRunner::new(temp.path())).unwrap();
    let second = bundle(&options(&config, &out_b), &mut FakeRunner::new(temp.path())).unwrap();

    let desktop_rel = "share/applications/org.yardtest.lab.desktop";
    let metainfo_rel = "share/metainfo/org.yardtest.lab.metainfo.xml";

    assert_eq!(
        std::fs::read(first.app.join(desktop_rel)).unwrap(),
        std::fs::read(second.app.join(desktop_rel)).unwrap(),
        "desktop entry bytes must be identical across runs"
    );
    assert_eq!(
        std::fs::read(first.app.join(metainfo_rel)).unwrap(),
        std::fs::read(second.app.join(metainfo_rel)).unwrap(),
        "metainfo bytes must be identical across runs"
    );
    assert_eq!(
        std::fs::read(first.app.join("install.sh")).unwrap(),
        std::fs::read(second.app.join("install.sh")).unwrap(),
        "install.sh bytes must be identical across runs"
    );
}

#[test]
fn desktop_entry_passes_desktop_file_validate_when_installed() {
    let temp = tempdir();

    // Minimal config.
    let min_out = temp.path().join("out-min");
    let min_bundled = bundle(
        &options(&under_test("plain"), &min_out),
        &mut FakeRunner::new(temp.path()),
    )
    .unwrap();
    let min_desktop = min_bundled
        .app
        .join("share/applications/test.yard.lab.desktop");

    // Full config with comment, categories, file types, and escaping.
    let full_dir = temp.path().join("full");
    std::fs::create_dir_all(&full_dir).unwrap();
    let full_config = write_config(
        &full_dir,
        " Lab\\Notes\tPro ",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        &format!(
            "[[file_types]]\n\
             name = \"Lab Notes\"\n\
             extensions = [\"labnote\"]\n\
             mime_type = \"application/x-labnote\"\n\
             \n\
             [release.linux]\n\
             comment = {}\n\
             categories = [\"Utility\", \"TextEditor\"]\n",
            toml_basic_string(" Fast\\clean\tnotes; ready "),
        ),
    );
    let full_out = temp.path().join("out-full");
    let full_bundled = bundle(
        &options(&full_config, &full_out),
        &mut FakeRunner::new(temp.path()),
    )
    .unwrap();
    let full_desktop = full_bundled
        .app
        .join("share/applications/org.yardtest.lab.desktop");

    let Some(validator) = find_on_path("desktop-file-validate") else {
        eprintln!(
            "skipping desktop-file-validate check: `desktop-file-validate` is not installed on PATH"
        );
        return;
    };

    for path in [&min_desktop, &full_desktop] {
        let output = Command::new(&validator)
            .arg(path)
            .output()
            .expect("desktop-file-validate should execute");
        assert!(
            output.status.success(),
            "desktop-file-validate failed for {}:\n{}\nstdout:\n{}\nstderr:\n{}",
            path.display(),
            std::fs::read_to_string(path).unwrap(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }
}

#[test]
fn metainfo_passes_appstreamcli_validate_when_installed() {
    let temp = tempdir();
    let cfg_dir = temp.path().join("product");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(
        cfg_dir.join("org.yardtest.lab.metainfo.xml"),
        TEMPLATE_WITH_EXISTING_FIELDS,
    )
    .unwrap();
    let config = write_config(
        &cfg_dir,
        "Lab",
        "1.0.0",
        "org.yardtest.lab",
        "yardlab",
        "[release.linux]\n\
         comment = \"Fast workspace for structured notes\"\n\
         categories = [\"Utility\", \"TextEditor\"]\n\
         metainfo = \"org.yardtest.lab.metainfo.xml\"\n",
    );

    let out = temp.path().join("out");
    let bundled = bundle(&options(&config, &out), &mut FakeRunner::new(temp.path())).unwrap();
    let metainfo = bundled
        .app
        .join("share/metainfo/org.yardtest.lab.metainfo.xml");
    let xml = std::fs::read_to_string(&metainfo).unwrap();
    assert_metainfo_fields(&xml, "org.yardtest.lab", "Lab", "1.0.0", Some("2026-01-01"));

    let Some(appstreamcli) = find_on_path("appstreamcli") else {
        eprintln!("skipping appstreamcli validate check: `appstreamcli` is not installed on PATH");
        return;
    };

    let output = Command::new(&appstreamcli)
        .args(["validate", "--no-net"])
        .arg(&metainfo)
        .output()
        .expect("appstreamcli should execute");
    assert!(
        output.status.success(),
        "appstreamcli validate --no-net failed for {}:\n{}\nstdout:\n{}\nstderr:\n{}",
        metainfo.display(),
        xml,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}
