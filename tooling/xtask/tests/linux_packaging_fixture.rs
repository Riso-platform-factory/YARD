#![cfg(feature = "dev")]
//! Acceptance tests for `linux-flatpak` part D (YARD #39): the Linux packaging
//! fixture at `examples/linux_packaging_fixture/`.

#[allow(dead_code)]
mod support;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use sha2::{Digest as _, Sha256};
use support::{DIGEST, FakeRunner, Recorded, tempdir};
use xtask::{
    Captured, Interrupt, LinuxArgs, LinuxFormat, LinuxHost, LinuxPackageBundled, Runner,
    bundle_linux, bundle_linux_flatpak, bundle_linux_package, desktop_entry,
};

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const EXPECTED_LICENSE: &str = "GPL-3.0-or-later";
const MINIMAL_FLATPAK_FINISH_ARGS: &[&str] = &[
    "--socket=wayland",
    "--socket=fallback-x11",
    "--share=ipc",
    "--device=dri",
];
const FAKE_DEB_BYTES: &[u8] = b"!<arch>\nfake-fixture-deb-bytes";
const FAKE_RPM_BYTES: &[u8] = b"\xed\xab\xee\xdb-fake-fixture-rpm-bytes";

type ToolHook = Box<dyn FnMut(&Recorded)>;
type SharedSnapshot = Arc<Mutex<Option<StagedSnapshot>>>;

#[derive(Debug, Default)]
struct StagedSnapshot {
    staged_root: PathBuf,
    manifest_text: String,
    files: BTreeMap<String, Vec<u8>>,
    modes: BTreeMap<String, u32>,
}

#[derive(Debug, Clone)]
struct AssetMapping {
    source: String,
    dest: String,
    mode: String,
}

fn fixture_dir() -> PathBuf {
    xtask::repository().join("examples/linux_packaging_fixture")
}

fn fixture_path() -> PathBuf {
    fixture_dir().join("product.toml")
}

fn fixture_metainfo_path() -> PathBuf {
    fixture_dir().join("metainfo.xml")
}

fn read_fixture() -> (PathBuf, yard_build_config::BuildConfig) {
    let path = fixture_path();
    let product = yard_build_config::read(&path)
        .unwrap_or_else(|error| panic!("could not read fixture {}: {error}", path.display()));
    (path, product)
}

fn entries(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn assert_no_staging_left_in(out: &Path) {
    if !out.is_dir() {
        return;
    }
    for name in entries(out) {
        assert!(
            !name.starts_with(".bundle-"),
            "staging directory left behind in --out: {name}"
        );
    }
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

fn dir_snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, current: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        if !current.exists() {
            return;
        }
        for entry in std::fs::read_dir(current).unwrap() {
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
                out.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn staged_file_modes(root: &Path) -> BTreeMap<String, u32> {
    fn walk(root: &Path, current: &Path, out: &mut BTreeMap<String, u32>) {
        if !current.exists() {
            return;
        }
        for entry in std::fs::read_dir(current).unwrap() {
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
                out.insert(rel, mode(&path));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn find_on_path(program: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(program);
        let Ok(metadata) = candidate.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o111 == 0 {
                continue;
            }
        }
        return Some(candidate);
    }
    None
}

fn flag_value<'a>(args: &'a [String], long: &str, short: Option<&str>) -> Option<&'a str> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == long || short.is_some_and(|s| arg == s) {
            return iter.next().map(String::as_str);
        }
        if let Some(val) = arg.strip_prefix(&format!("{long}=")) {
            return Some(val);
        }
        if let Some(s) = short
            && let Some(val) = arg.strip_prefix(&format!("{s}="))
        {
            return Some(val);
        }
    }
    None
}

fn resolve_arg_path(recorded: &Recorded, raw: &str) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        recorded
            .dir
            .clone()
            .unwrap_or_else(xtask::repository)
            .join(path)
    }
}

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

fn direct_children<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    tag: &str,
) -> Vec<roxmltree::Node<'a, 'input>> {
    node.children()
        .filter(|child| child.is_element() && child.tag_name().name() == tag)
        .collect()
}

fn read_template_summary() -> String {
    let path = fixture_metainfo_path();
    let xml = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("could not read {}: {err}", path.display()));
    let doc = roxmltree::Document::parse(&xml)
        .unwrap_or_else(|err| panic!("fixture metainfo.xml must be valid XML: {err}\n{xml}"));
    let root = doc.root_element();
    let summaries = direct_children(root, "summary");
    assert!(
        !summaries.is_empty(),
        "fixture metainfo.xml must declare <summary>:\n{xml}"
    );
    let text = summaries[0].text().unwrap_or_default().trim().to_owned();
    assert!(
        !text.is_empty(),
        "fixture metainfo.xml <summary> must be non-empty:\n{xml}"
    );
    text
}

fn assert_rendered_metainfo(
    xml: &str,
    product: &yard_build_config::BuildConfig,
    expected_summary: &str,
) {
    let doc = roxmltree::Document::parse(xml)
        .unwrap_or_else(|err| panic!("rendered metainfo must be valid XML: {err}\n{xml}"));
    let root = doc.root_element();
    assert_eq!(root.tag_name().name(), "component", "{xml}");
    assert_eq!(root.attribute("type"), Some("desktop-application"), "{xml}");

    let ids = direct_children(root, "id");
    assert_eq!(ids.len(), 1, "expected exactly one <id>:\n{xml}");
    assert_eq!(ids[0].text(), Some(product.identifier.as_str()), "{xml}");

    let names: Vec<_> = direct_children(root, "name")
        .into_iter()
        .filter(|n| n.attribute((XML_NS, "lang")).is_none())
        .collect();
    assert_eq!(
        names.len(),
        1,
        "expected exactly one unlocalized direct <name>:\n{xml}"
    );
    assert_eq!(names[0].text(), Some(product.name.as_str()), "{xml}");

    let expected_desktop = format!("{}.desktop", product.identifier);
    let launchables: Vec<_> = direct_children(root, "launchable")
        .into_iter()
        .filter(|n| n.attribute("type") == Some("desktop-id"))
        .collect();
    assert_eq!(
        launchables.len(),
        1,
        "expected exactly one desktop-id <launchable>:\n{xml}"
    );
    assert_eq!(
        launchables[0].text(),
        Some(expected_desktop.as_str()),
        "{xml}"
    );

    let releases_nodes = direct_children(root, "releases");
    assert_eq!(
        releases_nodes.len(),
        1,
        "expected exactly one <releases>:\n{xml}"
    );
    let releases = direct_children(releases_nodes[0], "release");
    assert!(
        !releases.is_empty(),
        "expected at least one <release> inside <releases>:\n{xml}"
    );
    assert_eq!(
        releases[0].attribute("version"),
        Some(product.version.as_str()),
        "rendered metainfo release version must match product.version:\n{xml}"
    );

    let summaries = direct_children(root, "summary");
    assert!(
        summaries
            .iter()
            .any(|node| node.text().map(str::trim) == Some(expected_summary)),
        "rendered metainfo must preserve the template's <summary> {expected_summary:?}:\n{xml}"
    );

    let metadata_licenses = direct_children(root, "metadata_license");
    assert_eq!(
        metadata_licenses
            .first()
            .and_then(|n| n.text())
            .map(str::trim),
        Some("CC0-1.0"),
        "rendered metainfo must preserve <metadata_license>CC0-1.0</metadata_license>:\n{xml}"
    );

    let project_licenses = direct_children(root, "project_license");
    assert_eq!(
        project_licenses
            .first()
            .and_then(|n| n.text())
            .map(str::trim),
        product.linux.license.as_deref(),
        "rendered metainfo must preserve <project_license>:\n{xml}"
    );

    let content_ratings = direct_children(root, "content_rating");
    assert!(
        content_ratings
            .iter()
            .any(|node| node.attribute("type") == Some("oars-1.1")),
        "rendered metainfo must preserve <content_rating type=\"oars-1.1\">:\n{xml}"
    );

    let homepages: Vec<_> = direct_children(root, "url")
        .into_iter()
        .filter(|node| node.attribute("type") == Some("homepage"))
        .collect();
    assert!(
        !homepages.is_empty(),
        "rendered metainfo must preserve <url type=\"homepage\">:\n{xml}"
    );
}

fn assert_fixture_desktop_entry(text: &str, product: &yard_build_config::BuildConfig) {
    assert_eq!(
        text,
        desktop_entry(product),
        "staged desktop entry must match xtask::desktop_entry(product)"
    );
    let fields = parse_desktop_entry(text);
    assert_eq!(
        fields.get("Name").map(String::as_str),
        Some(product.name.as_str()),
        "{text}"
    );
    assert_eq!(
        fields.get("Icon").map(String::as_str),
        Some(product.identifier.as_str()),
        "{text}"
    );
    assert_eq!(
        fields.get("StartupWMClass").map(String::as_str),
        Some(product.identifier.as_str()),
        "{text}"
    );
    let expected_comment = product
        .linux
        .comment
        .as_deref()
        .expect("fixture must set [release.linux].comment");
    assert_eq!(
        fields.get("Comment").map(String::as_str),
        Some(expected_comment),
        "{text}"
    );
    let expected_categories = format!("{};", product.linux.categories.join(";"));
    assert_eq!(
        fields.get("Categories").map(String::as_str),
        Some(expected_categories.as_str()),
        "{text}"
    );
    let expected_scheme = format!("x-scheme-handler/{};", product.url_scheme);
    assert!(
        fields
            .get("MimeType")
            .is_some_and(|mime| mime.contains(&expected_scheme)),
        "desktop entry MimeType must register {expected_scheme:?}:\n{text}"
    );
}

fn deb_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => panic!("unsupported test arch: {other}"),
    }
}

fn rpm_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        other => panic!("unsupported test arch: {other}"),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        write!(&mut out, "{byte:02x}").unwrap();
    }
    out
}

fn expected_digest(commands: &[Recorded], published_bytes: &[u8]) -> String {
    if commands.iter().any(|cmd| cmd.program == "sha256sum") {
        DIGEST.to_owned()
    } else {
        sha256_hex(published_bytes)
    }
}

fn assert_valid_sha256_hex(digest: &str) {
    assert_eq!(digest.len(), 64, "SHA-256 hex must be 64 chars: {digest:?}");
    assert!(
        digest
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "SHA-256 hex must be lowercase hex: {digest:?}"
    );
}

fn host_with_tools(temp: &Path, tools: &[&str]) -> LinuxHost {
    let bin = temp.join("fake-linux-tools");
    std::fs::create_dir_all(&bin).unwrap();
    for tool in tools {
        let path = bin.join(tool);
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    LinuxHost {
        system: "linux".into(),
        path: Some(OsString::from(bin)),
    }
}

fn icon_dimensions(path: &Path) -> (u32, u32) {
    let bytes = std::fs::read(path)
        .unwrap_or_else(|err| panic!("could not read icon {}: {err}", path.display()));
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .unwrap_or_else(|err| panic!("icon {} must be a valid PNG: {err}", path.display()));
    (img.width(), img.height())
}

/// Wraps `FakeRunner` to answer the `git` snapshot queries that
/// `bundle_linux_flatpak` makes without depending on uncommitted working-tree
/// state.
struct FlatpakGitRunner {
    inner: FakeRunner,
}

impl FlatpakGitRunner {
    fn new(folder: &Path) -> Self {
        Self {
            inner: FakeRunner::new(folder),
        }
    }

    fn commands(&self) -> &[Recorded] {
        &self.inner.commands
    }
}

impl Runner for FlatpakGitRunner {
    fn run(&mut self, command: &mut Command) -> Result<(), String> {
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
        if command.get_program() == "git" {
            let args: Vec<String> = command
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let stdout = match args.first().map(String::as_str) {
                Some("rev-parse") => b"0123456789abcdef0123456789abcdef01234567\n".to_vec(),
                Some("diff" | "ls-files") => Vec::new(),
                Some("ls-tree") => b"tracked\n".to_vec(),
                Some("show") => b"version = 4\n".to_vec(),
                other => panic!("unexpected git subcommand in Flatpak test: {other:?} ({args:?})"),
            };
            return Ok(Captured {
                success: true,
                status: "exit status: 0".into(),
                stdout,
                stderr: Vec::new(),
            });
        }
        self.inner.capture(command)
    }
}

/// Wraps `FakeRunner` to intercept `cargo-deb` and `cargo-generate-rpm`,
/// letting a hook inspect the staged root before staging cleans up and writing
/// fake package bytes to `--output` / `-o`.
struct PackageRunner {
    inner: FakeRunner,
    on_tool: Option<ToolHook>,
    captured_tools: Vec<String>,
}

impl PackageRunner {
    fn new(folder: &Path) -> Self {
        Self {
            inner: FakeRunner::new(folder),
            on_tool: None,
            captured_tools: Vec::new(),
        }
    }

    fn commands(&self) -> &[Recorded] {
        &self.inner.commands
    }

    fn tool_name(command: &Command) -> Option<&'static str> {
        let name = Path::new(command.get_program())
            .file_name()?
            .to_string_lossy()
            .into_owned();
        let stem = name
            .strip_suffix(".exe")
            .or_else(|| name.strip_suffix(".EXE"))
            .unwrap_or(&name);
        match stem {
            "cargo-deb" => Some("cargo-deb"),
            "cargo-generate-rpm" => Some("cargo-generate-rpm"),
            _ => None,
        }
    }

    fn record_tool(&mut self, tool: &'static str, command: &Command) -> Recorded {
        let recorded = Recorded {
            program: tool.to_owned(),
            path: PathBuf::from(command.get_program()),
            args: command
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            envs: command
                .get_envs()
                .map(|(k, v)| {
                    (
                        k.to_string_lossy().into_owned(),
                        v.map(|val| val.to_string_lossy().into_owned()),
                    )
                })
                .collect(),
            dir: command.get_current_dir().map(Path::to_path_buf),
            input: None,
        };
        self.inner.commands.push(recorded.clone());
        if let Some(hook) = &mut self.on_tool {
            hook(&recorded);
        }
        recorded
    }

    fn write_package(&self, tool: &'static str, recorded: &Recorded) {
        let out_raw = flag_value(&recorded.args, "--output", Some("-o"))
            .unwrap_or_else(|| panic!("{tool} must pass --output / -o: {:?}", recorded.args));
        let out_path = resolve_arg_path(recorded, out_raw);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let bytes = match tool {
            "cargo-deb" => FAKE_DEB_BYTES,
            "cargo-generate-rpm" => FAKE_RPM_BYTES,
            _ => unreachable!(),
        };
        std::fs::write(&out_path, bytes).unwrap();
    }
}

impl Runner for PackageRunner {
    fn run(&mut self, command: &mut Command) -> Result<(), String> {
        if let Some(tool) = Self::tool_name(command) {
            let recorded = self.record_tool(tool, command);
            self.write_package(tool, &recorded);
            return Ok(());
        }
        self.inner.run(command)
    }

    fn output(&mut self, command: &mut Command) -> Result<Vec<u8>, String> {
        if let Some(tool) = Self::tool_name(command) {
            let recorded = self.record_tool(tool, command);
            self.write_package(tool, &recorded);
            return Ok(b"package created\n".to_vec());
        }
        self.inner.output(command)
    }

    fn report(&mut self, command: &mut Command) -> Result<(bool, Vec<u8>), String> {
        self.inner.report(command)
    }

    fn input(&mut self, command: &mut Command, input: &[u8]) -> Result<Vec<u8>, String> {
        self.inner.input(command, input)
    }

    fn capture(&mut self, command: &mut Command) -> Result<Captured, String> {
        if let Some(tool) = Self::tool_name(command) {
            let recorded = self.record_tool(tool, command);
            self.captured_tools.push(tool.to_owned());
            self.write_package(tool, &recorded);
            return Ok(Captured {
                success: true,
                status: "exit status: 0".into(),
                stdout: b"package created\n".to_vec(),
                stderr: Vec::new(),
            });
        }
        self.inner.capture(command)
    }
}

fn parse_deb_assets(manifest: &toml::Value) -> Vec<AssetMapping> {
    let assets = manifest
        .get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(|m| m.get("deb"))
        .and_then(|d| d.get("assets"))
        .and_then(toml::Value::as_array)
        .unwrap_or_else(|| panic!("missing [package.metadata.deb].assets:\n{manifest}"));
    assets
        .iter()
        .map(|entry| {
            if let Some(arr) = entry.as_array() {
                assert_eq!(arr.len(), 3, "deb asset tuple must have 3 items: {arr:?}");
                AssetMapping {
                    source: arr[0].as_str().unwrap().to_owned(),
                    dest: arr[1].as_str().unwrap().to_owned(),
                    mode: arr[2].as_str().unwrap().to_owned(),
                }
            } else if let Some(table) = entry.as_table() {
                AssetMapping {
                    source: table["source"].as_str().unwrap().to_owned(),
                    dest: table["dest"].as_str().unwrap().to_owned(),
                    mode: table["mode"].as_str().unwrap().to_owned(),
                }
            } else {
                panic!("unexpected deb asset entry: {entry:?}");
            }
        })
        .collect()
}

fn parse_rpm_assets(manifest: &toml::Value) -> Vec<AssetMapping> {
    let assets = manifest
        .get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(|m| m.get("generate-rpm"))
        .and_then(|r| r.get("assets"))
        .and_then(toml::Value::as_array)
        .unwrap_or_else(|| panic!("missing [package.metadata.generate-rpm].assets:\n{manifest}"));
    assets
        .iter()
        .map(|entry| {
            let table = entry
                .as_table()
                .unwrap_or_else(|| panic!("rpm asset entry must be a table: {entry:?}"));
            AssetMapping {
                source: table["source"].as_str().unwrap().to_owned(),
                dest: table["dest"].as_str().unwrap().to_owned(),
                mode: table["mode"].as_str().unwrap().to_owned(),
            }
        })
        .collect()
}

fn resolved_asset_dest(asset: &AssetMapping) -> String {
    let dest = asset.dest.trim_start_matches('/');
    if dest.ends_with('/') {
        let filename = Path::new(&asset.source)
            .file_name()
            .unwrap()
            .to_string_lossy();
        format!("{dest}{filename}")
    } else {
        dest.to_owned()
    }
}

fn assert_asset_mapping<'a>(
    assets: &'a [AssetMapping],
    snapshot: &'a StagedSnapshot,
    expected_usr_path: &str,
    expected_mode: &str,
    require_leading_slash: bool,
) -> &'a [u8] {
    let asset = assets
        .iter()
        .find(|asset| resolved_asset_dest(asset) == expected_usr_path)
        .unwrap_or_else(|| panic!("missing asset for {expected_usr_path:?} in {assets:?}"));
    assert!(
        !Path::new(&asset.source).is_absolute() && !asset.source.contains(".."),
        "asset source {:?} must be relative inside the staged root",
        asset.source
    );
    if require_leading_slash {
        assert!(
            asset.dest.starts_with('/'),
            "RPM asset dest must start with '/': {:?}",
            asset.dest
        );
    }
    assert_eq!(
        asset.mode.trim_start_matches('0'),
        expected_mode.trim_start_matches('0'),
        "asset mode mismatch for {expected_usr_path}: got {:?}",
        asset.mode
    );
    let bytes = snapshot.files.get(&asset.source).unwrap_or_else(|| {
        panic!(
            "staged root missing asset source {:?}; staged files: {:?}",
            asset.source,
            snapshot.files.keys().collect::<Vec<_>>()
        )
    });
    if cfg!(unix) {
        let expected_octal = u32::from_str_radix(expected_mode, 8).unwrap();
        assert_eq!(
            snapshot.modes.get(&asset.source).copied(),
            Some(expected_octal),
            "staged file {:?} Unix mode mismatch",
            asset.source
        );
    }
    bytes.as_slice()
}

fn assert_staged_common_payload(
    assets: &[AssetMapping],
    snapshot: &StagedSnapshot,
    product: &yard_build_config::BuildConfig,
    expected_summary: &str,
    require_leading_slash: bool,
) {
    assert!(
        !snapshot.files.keys().any(|k| k.ends_with("install.sh")),
        "deb/rpm staging must never include install.sh: {:?}",
        snapshot.files.keys().collect::<Vec<_>>()
    );
    assert!(
        !assets
            .iter()
            .any(|asset| asset.source.ends_with("install.sh") || asset.dest.ends_with("install.sh")),
        "deb/rpm assets must never include install.sh: {assets:?}"
    );

    let file_name = yard_product::file_name(&product.name);
    let bin_bytes = assert_asset_mapping(
        assets,
        snapshot,
        &format!("usr/bin/{file_name}"),
        "0755",
        require_leading_slash,
    );
    assert_eq!(bin_bytes, b"the yard binary");

    let desktop_bytes = assert_asset_mapping(
        assets,
        snapshot,
        &format!("usr/share/applications/{}.desktop", product.identifier),
        "0644",
        require_leading_slash,
    );
    let desktop_text = std::str::from_utf8(desktop_bytes).expect("staged desktop entry UTF-8");
    assert_fixture_desktop_entry(desktop_text, product);

    let metainfo_bytes = assert_asset_mapping(
        assets,
        snapshot,
        &format!("usr/share/metainfo/{}.metainfo.xml", product.identifier),
        "0644",
        require_leading_slash,
    );
    let metainfo_xml = std::str::from_utf8(metainfo_bytes).expect("staged metainfo UTF-8");
    assert_rendered_metainfo(metainfo_xml, product, expected_summary);

    let (src_w, src_h) = icon_dimensions(&product.icon);
    let mut expected_sizes = vec![512u32];
    if src_w >= 1024 && src_h >= 1024 {
        expected_sizes.push(1024);
    }
    for size in expected_sizes {
        let icon_bytes = assert_asset_mapping(
            assets,
            snapshot,
            &format!(
                "usr/share/icons/hicolor/{size}x{size}/apps/{}.png",
                product.identifier
            ),
            "0644",
            require_leading_slash,
        );
        let decoded = image::load_from_memory_with_format(icon_bytes, image::ImageFormat::Png)
            .expect("staged icon must be a valid PNG");
        assert_eq!((decoded.width(), decoded.height()), (size, size));
    }

    if !product.file_types.is_empty() {
        assert_asset_mapping(
            assets,
            snapshot,
            &format!("usr/share/mime/packages/{}.xml", product.identifier),
            "0644",
            require_leading_slash,
        );
    }

    let repo = xtask::repository();
    for (notice_name, repo_rel) in [
        (
            "VSCode-NOTICE",
            "crates/yard_ui/assets/themes/vscode/NOTICE",
        ),
        ("Fonts-NOTICE", "crates/yard_ui/assets/fonts/NOTICE"),
        ("Lilex-OFL.txt", "crates/yard_ui/assets/fonts/lilex/OFL.txt"),
        ("Lucide-NOTICE", "crates/yard_ui/assets/lucide/NOTICE"),
    ] {
        let notice_bytes = assert_asset_mapping(
            assets,
            snapshot,
            &format!("usr/share/doc/{file_name}/{notice_name}"),
            "0644",
            require_leading_slash,
        );
        let expected_bytes = std::fs::read(repo.join(repo_rel)).unwrap();
        assert_eq!(
            notice_bytes,
            expected_bytes.as_slice(),
            "staged {notice_name} must match {repo_rel}"
        );
    }
}

#[test]
fn fixture_folder_is_not_a_crate_and_workspace_excludes_it() {
    let dir = fixture_dir();
    assert!(dir.is_dir(), "fixture folder must exist: {}", dir.display());
    assert!(
        !dir.join("Cargo.toml").exists(),
        "examples/linux_packaging_fixture must not contain a Cargo.toml"
    );
    assert!(
        fixture_path().is_file(),
        "fixture product.toml must exist: {}",
        fixture_path().display()
    );
    assert!(
        fixture_metainfo_path().is_file(),
        "fixture metainfo.xml must exist: {}",
        fixture_metainfo_path().display()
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
        excluded.contains(&"examples/linux_packaging_fixture"),
        "root Cargo.toml workspace.exclude must include \"examples/linux_packaging_fixture\": {excluded:?}"
    );
}

#[test]
fn fixture_reads_with_yard_identity_and_expected_linux_metadata() {
    let (fixture, product) = read_fixture();

    // Raw config uses relative paths for icon, metainfo, and license_file.
    let raw_text = std::fs::read_to_string(&fixture).unwrap();
    let raw: toml::Table = toml::from_str(&raw_text).unwrap();
    let raw_icon = raw
        .get("icon")
        .and_then(toml::Value::as_str)
        .expect("fixture product.toml must set icon");
    assert!(
        !Path::new(raw_icon).is_absolute(),
        "fixture icon must be a relative path: {raw_icon:?}"
    );
    let raw_linux = raw
        .get("release")
        .and_then(toml::Value::as_table)
        .and_then(|release| release.get("linux"))
        .and_then(toml::Value::as_table)
        .expect("fixture product.toml must declare [release.linux]");
    assert_eq!(
        raw_linux.get("metainfo").and_then(toml::Value::as_str),
        Some("metainfo.xml"),
        "fixture [release.linux].metainfo must be \"metainfo.xml\""
    );

    // Identity matches app/yard/product.toml and icon resolves.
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

    // [release.linux] fields are populated and resolve cleanly.
    assert!(
        !product.linux.network,
        "fixture should request minimal Flatpak permissions (network = false)"
    );
    let comment = product
        .linux
        .comment
        .as_deref()
        .expect("fixture must declare [release.linux].comment");
    assert!(
        !comment.trim().is_empty(),
        "fixture [release.linux].comment must be non-empty"
    );
    assert!(
        !product.linux.categories.is_empty(),
        "fixture must declare [release.linux].categories"
    );

    let metainfo = product
        .linux
        .metainfo
        .as_deref()
        .expect("fixture must declare [release.linux].metainfo");
    assert!(
        metainfo.is_file(),
        "fixture metainfo path must resolve to an existing file: {}",
        metainfo.display()
    );
    assert_eq!(
        metainfo.canonicalize().unwrap(),
        fixture_metainfo_path().canonicalize().unwrap(),
        "fixture [release.linux].metainfo must resolve to examples/linux_packaging_fixture/metainfo.xml"
    );

    assert_eq!(
        product.linux.license.as_deref(),
        Some(EXPECTED_LICENSE),
        "fixture [release.linux].license must match the repository licence"
    );
    let license_file = product
        .linux
        .license_file
        .as_deref()
        .expect("fixture must declare [release.linux].license_file");
    assert!(
        license_file.is_file(),
        "fixture license_file must resolve to an existing file: {}",
        license_file.display()
    );
    let repo_license = xtask::repository().join("LICENSE").canonicalize().unwrap();
    assert_eq!(
        license_file.canonicalize().unwrap(),
        repo_license,
        "fixture [release.linux].license_file must point at the repository's LICENSE"
    );

    let description = product
        .linux
        .description
        .as_deref()
        .expect("fixture must declare [release.linux].description");
    assert!(
        !description.trim().is_empty(),
        "fixture [release.linux].description must be non-empty"
    );

    let maintainer = product
        .linux
        .maintainer
        .as_deref()
        .expect("fixture must declare [release.linux].maintainer");
    assert!(
        !maintainer.trim().is_empty(),
        "fixture [release.linux].maintainer must be non-empty"
    );
    let maintainer_lower = maintainer.to_ascii_lowercase();
    assert!(
        [
            "example", "invalid", "test", "fixture", "sample", "dummy", "nobody",
        ]
        .iter()
        .any(|marker| maintainer_lower.contains(marker)),
        "fixture [release.linux].maintainer must be a plainly fake value: {maintainer:?}"
    );

    // Inspect the AppStream metainfo.xml template directly.
    let template_xml = std::fs::read_to_string(metainfo).unwrap();
    let doc = roxmltree::Document::parse(&template_xml).unwrap_or_else(|err| {
        panic!("fixture metainfo.xml must be well-formed XML: {err}\n{template_xml}")
    });
    let root = doc.root_element();
    assert_eq!(root.tag_name().name(), "component", "{template_xml}");
    assert_eq!(
        root.attribute("type"),
        Some("desktop-application"),
        "{template_xml}"
    );

    let ids = direct_children(root, "id");
    assert_eq!(
        ids.len(),
        1,
        "fixture metainfo.xml must declare exactly one <id>:\n{template_xml}"
    );
    assert_eq!(
        ids[0].text(),
        Some(product.identifier.as_str()),
        "fixture metainfo.xml <id> must match product identifier"
    );

    let summaries = direct_children(root, "summary");
    assert!(
        summaries
            .first()
            .and_then(|n| n.text())
            .is_some_and(|s| !s.trim().is_empty()),
        "fixture metainfo.xml must declare a non-empty <summary>:\n{template_xml}"
    );

    let descriptions = direct_children(root, "description");
    assert!(
        descriptions.first().is_some_and(|desc| {
            direct_children(*desc, "p")
                .iter()
                .any(|p| p.text().is_some_and(|text| !text.trim().is_empty()))
        }),
        "fixture metainfo.xml must declare <description> with non-empty <p> text:\n{template_xml}"
    );

    let metadata_licenses = direct_children(root, "metadata_license");
    assert_eq!(
        metadata_licenses
            .first()
            .and_then(|n| n.text())
            .map(str::trim),
        Some("CC0-1.0"),
        "fixture metainfo.xml must declare <metadata_license>CC0-1.0</metadata_license>"
    );

    let project_licenses = direct_children(root, "project_license");
    assert_eq!(
        project_licenses
            .first()
            .and_then(|n| n.text())
            .map(str::trim),
        Some(EXPECTED_LICENSE),
        "fixture metainfo.xml must declare <project_license>{EXPECTED_LICENSE}</project_license>"
    );

    let content_ratings = direct_children(root, "content_rating");
    assert!(
        content_ratings
            .iter()
            .any(|node| node.attribute("type") == Some("oars-1.1")),
        "fixture metainfo.xml must declare <content_rating type=\"oars-1.1\">:\n{template_xml}"
    );

    let homepages: Vec<_> = direct_children(root, "url")
        .into_iter()
        .filter(|node| node.attribute("type") == Some("homepage"))
        .collect();
    assert!(
        homepages.first().and_then(|n| n.text()).is_some_and(|url| {
            let url = url.trim();
            url.starts_with("https://") || url.starts_with("http://")
        }),
        "fixture metainfo.xml must declare <url type=\"homepage\"> with an http(s) URL:\n{template_xml}"
    );
}

#[test]
fn tarball_bundle_renders_fixture_desktop_entry_and_metainfo() {
    let (fixture, product) = read_fixture();
    let template_summary = read_template_summary();

    let temp = tempdir();
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());

    let bundled = bundle_linux(
        &LinuxArgs {
            format: LinuxFormat::Tarball,
            config: Some(fixture.clone()),
            out: Some(out.clone()),
            ..LinuxArgs::default()
        },
        "linux",
        &Interrupt::default(),
        &mut runner,
    )
    .expect("tarball bundle of fixture should succeed");

    assert_no_staging_left_in(&out);

    let build = runner
        .commands
        .iter()
        .find(|cmd| cmd.program == "cargo" && cmd.args.first().map(String::as_str) == Some("build"))
        .expect("expected cargo build command");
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

    let desktop_path = bundled
        .app
        .join(format!("share/applications/{}.desktop", product.identifier));
    let desktop_text = std::fs::read_to_string(&desktop_path).unwrap_or_else(|err| {
        panic!(
            "expected desktop entry at {}: {err}",
            desktop_path.display()
        )
    });
    assert_fixture_desktop_entry(&desktop_text, &product);

    let metainfo_path = bundled.app.join(format!(
        "share/metainfo/{}.metainfo.xml",
        product.identifier
    ));
    let metainfo_xml = std::fs::read_to_string(&metainfo_path)
        .unwrap_or_else(|err| panic!("expected metainfo at {}: {err}", metainfo_path.display()));
    assert_rendered_metainfo(&metainfo_xml, &product, &template_summary);
}

#[test]
fn flatpak_manifest_only_writes_fixture_manifest_with_minimal_finish_args() {
    let (fixture, product) = read_fixture();
    let template_summary = read_template_summary();
    let file_name = yard_product::file_name(&product.name);

    for system in ["macos", "linux", "windows"] {
        let temp = tempdir();
        let out = temp.path().join("out");
        let mut runner = FlatpakGitRunner::new(temp.path());

        let bundled = bundle_linux_flatpak(
            &LinuxArgs {
                format: LinuxFormat::Flatpak,
                manifest_only: true,
                config: Some(fixture.clone()),
                out: Some(out.clone()),
                ..LinuxArgs::default()
            },
            &LinuxHost {
                system: system.into(),
                path: None,
            },
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|err| {
            panic!("flatpak --manifest-only should succeed on host {system}: {err:?}")
        });

        assert_no_staging_left_in(&out);
        assert_eq!(
            bundled.manifest,
            out.join(format!("{}.json", product.identifier))
        );
        assert_eq!(bundled.share, out.join("share"));
        assert_eq!(bundled.sources, None);
        assert!(bundled.manifest.is_file());
        assert!(bundled.share.is_dir());
        assert!(!out.join("vendor.tar").exists());
        assert!(!out.join("cargo-config.toml").exists());

        assert!(
            !runner.commands().iter().any(|cmd| {
                cmd.program == "cargo"
                    && matches!(
                        cmd.args.first().map(String::as_str),
                        Some("build" | "vendor")
                    )
            }),
            "{system}: --manifest-only must not invoke cargo build or cargo vendor: {:?}",
            runner.commands()
        );

        let manifest_text = std::fs::read_to_string(&bundled.manifest).unwrap();
        let manifest: Value = serde_json::from_str(&manifest_text)
            .unwrap_or_else(|err| panic!("{system}: manifest must be valid JSON: {err}"));

        assert_eq!(manifest["id"].as_str(), Some(product.identifier.as_str()));
        assert_eq!(manifest["command"].as_str(), Some(file_name.as_str()));
        assert_eq!(
            manifest["runtime"].as_str(),
            Some("org.freedesktop.Platform")
        );
        assert_eq!(manifest["runtime-version"].as_str(), Some("26.08"));
        assert_eq!(manifest["sdk"].as_str(), Some("org.freedesktop.Sdk"));

        let finish_args: Vec<&str> = manifest["finish-args"]
            .as_array()
            .expect("manifest must declare finish-args array")
            .iter()
            .map(|item| item.as_str().expect("finish-args entry must be a string"))
            .collect();
        assert_eq!(
            finish_args, MINIMAL_FLATPAK_FINISH_ARGS,
            "{system}: fixture Flatpak manifest must carry only the minimal finish-args"
        );

        let desktop_text = std::fs::read_to_string(
            bundled
                .share
                .join(format!("applications/{}.desktop", product.identifier)),
        )
        .unwrap();
        assert_fixture_desktop_entry(&desktop_text, &product);

        let metainfo_xml = std::fs::read_to_string(
            bundled
                .share
                .join(format!("metainfo/{}.metainfo.xml", product.identifier)),
        )
        .unwrap();
        assert_rendered_metainfo(&metainfo_xml, &product, &template_summary);
    }
}

#[test]
fn deb_stages_fixture_license_file_and_metadata() {
    let (fixture, product) = read_fixture();
    let template_summary = read_template_summary();
    let file_name = yard_product::file_name(&product.name);
    let expected_license_bytes =
        std::fs::read(product.linux.license_file.as_ref().unwrap()).unwrap();
    let expected_description = product.linux.description.as_deref().unwrap();
    let expected_maintainer = product.linux.maintainer.as_deref().unwrap();
    let expected_license = product.linux.license.as_deref().unwrap();

    let temp = tempdir();
    let out = temp.path().join("out");
    let host = host_with_tools(temp.path(), &["cargo-deb"]);

    let snapshot_slot: SharedSnapshot = Arc::new(Mutex::new(None));
    let capture_slot = snapshot_slot.clone();
    let mut runner = PackageRunner::new(temp.path());
    runner.on_tool = Some(Box::new(move |recorded| {
        assert_eq!(recorded.program, "cargo-deb");
        let manifest_raw = flag_value(&recorded.args, "--manifest-path", None)
            .expect("cargo-deb must receive --manifest-path <staged>/Cargo.toml");
        let manifest_path = resolve_arg_path(recorded, manifest_raw);
        let staged_root = manifest_path.parent().unwrap().to_path_buf();
        *capture_slot.lock().unwrap() = Some(StagedSnapshot {
            manifest_text: std::fs::read_to_string(&manifest_path).unwrap(),
            files: dir_snapshot(&staged_root),
            modes: staged_file_modes(&staged_root),
            staged_root,
        });
    }));

    let bundled = bundle_linux_package(
        &LinuxArgs {
            format: LinuxFormat::Deb,
            config: Some(fixture.clone()),
            out: Some(out.clone()),
            ..LinuxArgs::default()
        },
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect("deb packaging of fixture should succeed");

    let expected_name = format!("{file_name}_{}_{}.deb", product.version, deb_arch());
    let expected_path = out.join(&expected_name);
    let digest = expected_digest(runner.commands(), FAKE_DEB_BYTES);
    assert_valid_sha256_hex(&bundled.package.1);
    assert_eq!(
        bundled,
        LinuxPackageBundled {
            package: (expected_path.clone(), digest),
        }
    );
    assert_eq!(std::fs::read(&expected_path).unwrap(), FAKE_DEB_BYTES);
    assert_eq!(entries(&out), vec![expected_name]);
    assert_no_staging_left_in(&out);

    assert_eq!(runner.captured_tools, vec!["cargo-deb"]);
    let deb_cmd = runner
        .commands()
        .iter()
        .find(|cmd| cmd.program == "cargo-deb")
        .expect("cargo-deb command recorded");
    assert!(
        deb_cmd.args.iter().any(|arg| arg == "--no-build"),
        "cargo-deb must receive --no-build: {:?}",
        deb_cmd.args
    );
    assert_eq!(
        flag_value(&deb_cmd.args, "--deb-version", None),
        Some(product.version.as_str())
    );

    let snapshot = snapshot_slot
        .lock()
        .unwrap()
        .take()
        .expect("on_tool hook ran");
    assert!(
        !snapshot.staged_root.exists(),
        "staging root must be cleaned up after publishing"
    );

    let manifest: toml::Value = toml::from_str(&snapshot.manifest_text)
        .unwrap_or_else(|err| panic!("staged Cargo.toml must be valid TOML: {err}"));
    let pkg = &manifest["package"];
    let deb = &pkg["metadata"]["deb"];
    assert_eq!(
        deb.get("name")
            .or_else(|| pkg.get("name"))
            .and_then(toml::Value::as_str),
        Some(file_name.as_str())
    );
    assert_eq!(pkg["license"].as_str(), Some(expected_license));
    let pkg_desc = pkg
        .get("description")
        .and_then(toml::Value::as_str)
        .unwrap_or("");
    let ext_desc = deb
        .get("extended-description")
        .and_then(toml::Value::as_str)
        .unwrap_or("");
    assert!(
        pkg_desc.contains(expected_description) || ext_desc.contains(expected_description),
        "staged Cargo.toml must include fixture description:\n{manifest}"
    );
    assert_eq!(deb["maintainer"].as_str(), Some(expected_maintainer));
    assert!(
        deb.get("copyright")
            .and_then(toml::Value::as_str)
            .is_some_and(|c| !c.trim().is_empty()),
        "deb metadata must define copyright"
    );
    let depends = deb.get("depends").and_then(toml::Value::as_str).unwrap();
    let dependencies: Vec<&str> = depends
        .split(',')
        .filter_map(|entry| entry.split_whitespace().next())
        .collect();
    for required in [
        "$auto",
        "libwayland-client0",
        "libwayland-cursor0",
        "libwayland-egl1",
        "libvulkan1",
        "libegl1",
    ] {
        assert!(
            dependencies.contains(&required),
            "deb metadata omits {required}: {depends}"
        );
    }

    // Fixture license_file is staged and wired into [package.metadata.deb].license-file.
    let license_entry = deb
        .get("license-file")
        .and_then(toml::Value::as_array)
        .expect("[package.metadata.deb].license-file must be a 2-string array");
    assert_eq!(license_entry.len(), 2, "{license_entry:?}");
    let license_rel = license_entry[0].as_str().unwrap();
    assert_eq!(license_entry[1].as_str(), Some("0"));
    assert!(
        !license_rel.is_empty()
            && !Path::new(license_rel).is_absolute()
            && !license_rel.contains(".."),
        "cargo-deb license-file {license_rel:?} must be relative inside staging"
    );
    let staged_license_bytes = snapshot.files.get(license_rel).unwrap_or_else(|| {
        panic!(
            "staged root missing cargo-deb license-file {license_rel:?}; staged files: {:?}",
            snapshot.files.keys().collect::<Vec<_>>()
        )
    });
    assert_eq!(
        staged_license_bytes.as_slice(),
        expected_license_bytes.as_slice(),
        "staged cargo-deb license-file must match the fixture's license_file"
    );
    if cfg!(unix) {
        assert_eq!(
            snapshot.modes.get(license_rel).copied(),
            Some(0o644),
            "staged cargo-deb license-file must have mode 0644"
        );
    }

    let assets = parse_deb_assets(&manifest);
    assert_staged_common_payload(&assets, &snapshot, &product, &template_summary, false);
}

#[test]
fn rpm_stages_fixture_license_file_and_metadata() {
    let (fixture, product) = read_fixture();
    let template_summary = read_template_summary();
    let file_name = yard_product::file_name(&product.name);
    let expected_license_bytes =
        std::fs::read(product.linux.license_file.as_ref().unwrap()).unwrap();
    let expected_description = product.linux.description.as_deref().unwrap();
    let expected_license = product.linux.license.as_deref().unwrap();

    let temp = tempdir();
    let out = temp.path().join("out");
    let host = host_with_tools(temp.path(), &["cargo-generate-rpm"]);

    let snapshot_slot: SharedSnapshot = Arc::new(Mutex::new(None));
    let capture_slot = snapshot_slot.clone();
    let mut runner = PackageRunner::new(temp.path());
    runner.on_tool = Some(Box::new(move |recorded| {
        assert_eq!(recorded.program, "cargo-generate-rpm");
        let pkg_raw = flag_value(&recorded.args, "--package", Some("-p"))
            .expect("cargo-generate-rpm must receive -p / --package <staged_root>");
        let staged_root = resolve_arg_path(recorded, pkg_raw);
        let manifest_path = staged_root.join("Cargo.toml");
        *capture_slot.lock().unwrap() = Some(StagedSnapshot {
            manifest_text: std::fs::read_to_string(&manifest_path).unwrap(),
            files: dir_snapshot(&staged_root),
            modes: staged_file_modes(&staged_root),
            staged_root,
        });
    }));

    let bundled = bundle_linux_package(
        &LinuxArgs {
            format: LinuxFormat::Rpm,
            config: Some(fixture.clone()),
            out: Some(out.clone()),
            ..LinuxArgs::default()
        },
        &host,
        &Interrupt::default(),
        &mut runner,
    )
    .expect("rpm packaging of fixture should succeed");

    let expected_name = format!("{file_name}-{}-1.{}.rpm", product.version, rpm_arch());
    let expected_path = out.join(&expected_name);
    let digest = expected_digest(runner.commands(), FAKE_RPM_BYTES);
    assert_valid_sha256_hex(&bundled.package.1);
    assert_eq!(
        bundled,
        LinuxPackageBundled {
            package: (expected_path.clone(), digest),
        }
    );
    assert_eq!(std::fs::read(&expected_path).unwrap(), FAKE_RPM_BYTES);
    assert_eq!(entries(&out), vec![expected_name]);
    assert_no_staging_left_in(&out);

    assert_eq!(runner.captured_tools, vec!["cargo-generate-rpm"]);
    let rpm_cmd = runner
        .commands()
        .iter()
        .find(|cmd| cmd.program == "cargo-generate-rpm")
        .expect("cargo-generate-rpm command recorded");

    let snapshot = snapshot_slot
        .lock()
        .unwrap()
        .take()
        .expect("on_tool hook ran");
    assert!(
        !snapshot.staged_root.exists(),
        "staging root must be cleaned up after publishing"
    );

    let manifest: toml::Value = toml::from_str(&snapshot.manifest_text)
        .unwrap_or_else(|err| panic!("staged Cargo.toml must be valid TOML: {err}"));
    let pkg = &manifest["package"];
    let rpm = &pkg["metadata"]["generate-rpm"];
    assert_eq!(
        rpm.get("name")
            .or_else(|| pkg.get("name"))
            .and_then(toml::Value::as_str),
        Some(file_name.as_str())
    );
    assert_eq!(
        rpm.get("version")
            .or_else(|| pkg.get("version"))
            .and_then(toml::Value::as_str),
        Some(product.version.as_str())
    );
    assert_eq!(
        rpm.get("license")
            .or_else(|| pkg.get("license"))
            .and_then(toml::Value::as_str),
        Some(expected_license)
    );
    let summary = rpm
        .get("summary")
        .or_else(|| pkg.get("description"))
        .and_then(toml::Value::as_str)
        .unwrap_or("");
    let rpm_desc = rpm
        .get("description")
        .or_else(|| pkg.get("description"))
        .and_then(toml::Value::as_str)
        .unwrap_or("");
    assert!(
        summary.contains(expected_description) || rpm_desc.contains(expected_description),
        "staged RPM manifest must carry fixture description:\n{manifest}"
    );
    if let Some(auto_req) = rpm.get("auto-req").and_then(toml::Value::as_str) {
        assert!(
            matches!(auto_req, "auto" | "builtin" | "find-requires"),
            "RPM auto-requires must stay enabled: {auto_req:?}"
        );
    }
    if let Some(flag) = flag_value(&rpm_cmd.args, "--auto-req", None) {
        assert!(
            matches!(flag, "auto" | "builtin" | "find-requires"),
            "cargo-generate-rpm --auto-req must stay enabled: {flag:?}"
        );
    }

    let assets = parse_rpm_assets(&manifest);
    let license_bytes = assert_asset_mapping(
        &assets,
        &snapshot,
        &format!("usr/share/licenses/{file_name}/LICENSE"),
        "0644",
        true,
    );
    assert_eq!(
        license_bytes,
        expected_license_bytes.as_slice(),
        "staged RPM license asset must match the fixture's license_file"
    );

    assert_staged_common_payload(&assets, &snapshot, &product, &template_summary, true);
}

#[test]
fn fixture_desktop_entry_validates_with_desktop_file_validate_when_installed() {
    let (fixture, product) = read_fixture();
    let temp = tempdir();
    let out = temp.path().join("out");
    let bundled = bundle_linux(
        &LinuxArgs {
            format: LinuxFormat::Tarball,
            config: Some(fixture),
            out: Some(out),
            ..LinuxArgs::default()
        },
        "linux",
        &Interrupt::default(),
        &mut FakeRunner::new(temp.path()),
    )
    .expect("tarball bundle of fixture should succeed");

    let desktop_path = bundled
        .app
        .join(format!("share/applications/{}.desktop", product.identifier));
    let desktop_text = std::fs::read_to_string(&desktop_path).unwrap();
    assert_fixture_desktop_entry(&desktop_text, &product);

    let Some(validator) = find_on_path("desktop-file-validate") else {
        eprintln!(
            "skipping desktop-file-validate check for linux_packaging_fixture: `desktop-file-validate` is not installed on PATH"
        );
        return;
    };

    let output = Command::new(&validator)
        .arg(&desktop_path)
        .output()
        .expect("desktop-file-validate should execute");
    assert!(
        output.status.success(),
        "desktop-file-validate failed for {}:\n{}\nstdout:\n{}\nstderr:\n{}",
        desktop_path.display(),
        desktop_text,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[test]
fn fixture_metainfo_validates_with_appstreamcli_when_installed() {
    let (fixture, product) = read_fixture();
    let template_summary = read_template_summary();
    let temp = tempdir();
    let out = temp.path().join("out");
    let bundled = bundle_linux(
        &LinuxArgs {
            format: LinuxFormat::Tarball,
            config: Some(fixture),
            out: Some(out),
            ..LinuxArgs::default()
        },
        "linux",
        &Interrupt::default(),
        &mut FakeRunner::new(temp.path()),
    )
    .expect("tarball bundle of fixture should succeed");

    let metainfo_path = bundled.app.join(format!(
        "share/metainfo/{}.metainfo.xml",
        product.identifier
    ));
    let metainfo_xml = std::fs::read_to_string(&metainfo_path).unwrap();
    assert_rendered_metainfo(&metainfo_xml, &product, &template_summary);

    let Some(appstreamcli) = find_on_path("appstreamcli") else {
        eprintln!(
            "skipping appstreamcli validate check for linux_packaging_fixture: `appstreamcli` is not installed on PATH"
        );
        return;
    };

    let output = Command::new(&appstreamcli)
        .args(["validate", "--no-net"])
        .arg(&metainfo_path)
        .output()
        .expect("appstreamcli should execute");
    assert!(
        output.status.success(),
        "appstreamcli validate --no-net failed for {}:\n{}\nstdout:\n{}\nstderr:\n{}",
        metainfo_path.display(),
        metainfo_xml,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}
