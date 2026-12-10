//! Imports the pinned Lucide release into YARD's 16×16 icon grid.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::fs::{self, File};
use std::io::{self, Cursor, Read, Seek};
use std::path::{Path, PathBuf};

use roxmltree::Document;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use super::bundle::{Staging, repository};

pub const LUCIDE_VERSION: &str = "1.89.0";
const LUCIDE_ARCHIVE_SHA256: &str =
    "2a52c519abcb0613a3ce9536e0b7b59a1f33c9fe2cbb060136350d77d3e96883";
const LUCIDE_ARCHIVE_PIN: ArchivePin<'static> = ArchivePin {
    sha256: LUCIDE_ARCHIVE_SHA256,
    exact_size: Some(1_665_896),
};

const MAX_ARCHIVE_ENTRIES: usize = 16_384;
const MAX_ARCHIVE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_SVG_BYTES: usize = 16 * 1024;
const MAX_METADATA_BYTES: usize = 64 * 1024;

const ZED_DUPLICATES: &[&str] = &[
    "x",
    "minus",
    "triangle-exclamation-point",
    "circle-x",
    "loader-circle",
    "user",
    "panel-left-open",
    "panel-left-close",
    "panel-right-open",
    "panel-right-close",
];

const KEYCAPS: &[&str] = &[
    "arrow_left",
    "arrow_right",
    "backspace",
    "command",
    "control",
    "delete",
    "escape",
    "option",
    "page_down",
    "page_up",
    "return",
    "shift",
    "space",
    "tab",
];

const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
const LUCIDE_ROOT_ATTRIBUTES: &[(&str, &str)] = &[
    ("width", "24"),
    ("height", "24"),
    ("viewBox", "0 0 24 24"),
    ("fill", "none"),
    ("stroke", "currentColor"),
    ("stroke-width", "2"),
    ("stroke-linecap", "round"),
    ("stroke-linejoin", "round"),
];

const SVG_START: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" "#,
    r#"fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#,
    r#"<g transform="translate(.8 .8) scale(.6)">"#,
);

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImportedLucide {
    pub converted: usize,
    pub deprecated: usize,
    pub aliases: usize,
    pub zed_duplicates: usize,
    pub zed_collisions: usize,
}

#[derive(Debug)]
pub enum ImportLucideError {
    Io(io::Error),
    UnpinnedArchive,
    InvalidArchive(String),
    InvalidZedSource { path: PathBuf, reason: &'static str },
    WrongVersion { found: String },
    MissingIconsDir,
    InvalidMetadata { icon: String, reason: String },
    InvalidSvg { icon: String, reason: String },
    ExternalResource { icon: String },
}

impl fmt::Display for ImportLucideError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::UnpinnedArchive => write!(
                f,
                "updating the bundled icons requires the pinned lucide-icons-{LUCIDE_VERSION}.zip archive (SHA-256 {LUCIDE_ARCHIVE_SHA256})"
            ),
            Self::InvalidArchive(reason) => write!(f, "invalid Lucide archive: {reason}"),
            Self::InvalidZedSource { path, reason } => write!(f, "{}: {reason}", path.display()),
            Self::WrongVersion { found } => {
                write!(f, "expected Lucide {LUCIDE_VERSION}, found {found}")
            }
            Self::MissingIconsDir => write!(f, "archive contains no icons/ files"),
            Self::InvalidMetadata { icon, reason } => write!(f, "{icon}.json: {reason}"),
            Self::InvalidSvg { icon, reason } => write!(f, "{icon}.svg: {reason}"),
            Self::ExternalResource { icon } => {
                write!(f, "{icon}.svg: images and external resources are forbidden")
            }
        }
    }
}

impl std::error::Error for ImportLucideError {}

impl From<io::Error> for ImportLucideError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Deserialize)]
struct Metadata {
    #[serde(default)]
    deprecated: bool,
    #[serde(default)]
    aliases: Vec<Alias>,
}

#[derive(Deserialize)]
struct Alias {
    name: String,
}

#[derive(Clone, Copy)]
struct ArchivePin<'a> {
    sha256: &'a str,
    exact_size: Option<u64>,
}

/// Validates the complete input before publishing any changes to the output.
pub fn import_lucide(archive: &Path, out_dir: &Path) -> Result<ImportedLucide, ImportLucideError> {
    import_with_pin(
        archive,
        out_dir,
        &repository().join("crates/yard_ui"),
        LUCIDE_ARCHIVE_PIN,
    )
}

/// Runs the importer against a fixture `yard_ui` tree and a lowercase hex SHA-256.
/// Use the fixture's `assets/lucide` as `out_dir` to exercise the bundled import.
#[doc(hidden)]
pub fn import_lucide_for_test(
    archive: &Path,
    out_dir: &Path,
    yard_ui: &Path,
    expected_sha256: &str,
) -> Result<ImportedLucide, ImportLucideError> {
    import_with_pin(
        archive,
        out_dir,
        yard_ui,
        ArchivePin {
            sha256: expected_sha256,
            exact_size: None,
        },
    )
}

fn import_with_pin(
    archive: &Path,
    out_dir: &Path,
    yard_ui: &Path,
    pin: ArchivePin<'_>,
) -> Result<ImportedLucide, ImportLucideError> {
    let _span = tracing::info_span!("import-lucide").entered();
    match import(archive, out_dir, yard_ui, pin) {
        Ok(counts) => {
            tracing::debug!(
                converted = counts.converted,
                deprecated = counts.deprecated,
                aliases = counts.aliases,
                zed_duplicates = counts.zed_duplicates,
                zed_collisions = counts.zed_collisions,
                "published normalized icons"
            );
            Ok(counts)
        }
        Err(error @ ImportLucideError::Io(_)) => Err(error),
        Err(error) => {
            tracing::info!("refused invalid Lucide input");
            Err(error)
        }
    }
}

fn import(
    archive: &Path,
    out_dir: &Path,
    yard_ui: &Path,
    pin: ArchivePin<'_>,
) -> Result<ImportedLucide, ImportLucideError> {
    let out_dir = resolve_destination(out_dir)?;
    let bundled = resolve_destination(&yard_ui.join("assets/lucide"))?;
    let updates_bundle = same_destination(&out_dir, &bundled)?;
    let sources = read_archive(archive, updates_bundle.then_some(pin))?;
    let zed = zed_svg_names(&yard_ui.join("assets/icons"))?;
    let (files, counts) = convert_archive(sources, &zed)?;
    let catalog = updates_bundle
        .then(|| render_catalog(&files, &zed))
        .transpose()?;
    let catalog_path = yard_ui.join("src/icon/catalog.rs");
    let catalog = catalog.map(|source| (catalog_path.as_path(), source));
    publish(&out_dir, files, catalog).inspect_err(|error| {
        log::error!("could not publish Lucide icons: {error}");
    })?;
    Ok(counts)
}

// Scratch output folders may be new. Resolve their existing ancestors before
// comparing destinations, and propagate errors for dangling symlinks.
fn resolve_destination(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    match path.canonicalize() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if path.symlink_metadata().is_ok() {
                return Err(error);
            }
            match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) => Ok(resolve_destination(parent)?.join(name)),
                _ => Err(error),
            }
        }
        result => result,
    }
}

fn same_destination(path: &Path, bundled: &Path) -> io::Result<bool> {
    if path == bundled || same_existing_path(path, bundled)? {
        return Ok(true);
    }
    let Some((name, parent)) = path.file_name().zip(path.parent()) else {
        return Ok(false);
    };
    let bundled_parent = bundled.parent().expect("bundled directory has a parent");
    let bundled_name = bundled.file_name().expect("bundled directory has a name");
    if !name.eq_ignore_ascii_case(bundled_name) || !same_existing_path(parent, bundled_parent)? {
        return Ok(false);
    }
    // An absent destination can still alias the bundled path on a volume
    // where the known sibling's name can be opened with either spelling.
    Ok(name == bundled_name
        || same_existing_path(&bundled_parent.join("icons"), &bundled_parent.join("ICONS"))?)
}

fn same_existing_path(path: &Path, other: &Path) -> io::Result<bool> {
    // On case-insensitive Unix filesystems, canonicalization can retain the
    // spelling of the input even when both paths identify the same directory.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;

        let identity = |path: &Path| match path.metadata() {
            Ok(metadata) => Ok(Some((metadata.dev(), metadata.ino()))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        };
        let path_id = identity(path)?;
        Ok(path_id.is_some() && path_id == identity(other)?)
    }
    #[cfg(not(unix))]
    {
        let canonical = |path: &Path| match path.canonicalize() {
            Ok(path) => Ok(Some(path)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        };
        let path = canonical(path)?;
        Ok(path.is_some() && path == canonical(other)?)
    }
}

struct IconSources {
    svgs: BTreeMap<String, Vec<u8>>,
    metadata: BTreeMap<String, Metadata>,
}

fn read_archive(
    path: &Path,
    pin: Option<ArchivePin<'_>>,
) -> Result<IconSources, ImportLucideError> {
    let file = File::open(path).inspect_err(|error| {
        log::error!(
            "could not read the Lucide archive {}: {error}",
            path.display()
        );
    })?;
    if let Some(pin) = pin {
        // Parse the same bounded byte buffer that was hashed, even if the
        // archive on disk changes during the import.
        let mut bytes = Vec::new();
        let limit = pin.exact_size.unwrap_or(MAX_ARCHIVE_BYTES);
        file.take(limit + 1).read_to_end(&mut bytes)?;
        let size = bytes.len() as u64;
        if size > limit
            || pin.exact_size.is_some_and(|expected| size != expected)
            || format!("{:x}", Sha256::digest(&bytes)) != pin.sha256
        {
            return Err(ImportLucideError::UnpinnedArchive);
        }
        read_zip(Cursor::new(bytes), None)
    } else {
        read_zip(file, Some(path))
    }
}

fn read_zip(
    file: impl Read + Seek,
    unverified_path: Option<&Path>,
) -> Result<IconSources, ImportLucideError> {
    let invalid = |reason: &str| ImportLucideError::InvalidArchive(reason.to_owned());
    let mut zip = ZipArchive::new(file)
        .map_err(|error| ImportLucideError::InvalidArchive(error.to_string()))?;
    if zip.len() > MAX_ARCHIVE_ENTRIES {
        return Err(invalid("archive exceeds the entry count limit"));
    }
    if zip.has_duplicate_names() {
        return Err(invalid("duplicate archive entry names"));
    }
    let mut svgs = BTreeMap::new();
    let mut metadata = BTreeMap::new();
    let mut archive_root = None;
    let mut outside_icons = false;
    let mut remaining_bytes = MAX_ARCHIVE_BYTES;
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|error| ImportLucideError::InvalidArchive(error.to_string()))?;
        let name = entry
            .name()
            .map_err(|_| invalid("invalid archive entry name"))?;
        let (first, rest) = name.split_once('/').unwrap_or((&name, ""));
        let (root, relative) = if let Some(version) = first.strip_prefix("lucide-") {
            check_version(version)?;
            (first, rest)
        } else {
            // The GitHub release zip contains icons/ directly. Its version is in
            // the release filename. Source snapshots identify it in their root.
            if first == "icons"
                && let Some(path) = unverified_path
            {
                let version = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.strip_prefix("lucide-icons-"))
                    .and_then(|name| name.strip_suffix(".zip"))
                    .ok_or_else(|| invalid("expected lucide-icons-<version>.zip"))?;
                check_version(version)?;
            }
            ("", name.as_ref())
        };
        if entry.is_dir()
            && !entry.is_symlink()
            && (relative == "icons/" || (!root.is_empty() && relative.is_empty()))
        {
            continue;
        }
        let Some(name) = relative.strip_prefix("icons/") else {
            outside_icons = true;
            continue;
        };
        if archive_root
            .as_deref()
            .is_some_and(|previous| previous != root)
        {
            return Err(invalid("mixed icon roots"));
        }
        archive_root.get_or_insert_with(|| root.to_owned());

        let (icon, extension) = name
            .rsplit_once('.')
            .ok_or_else(|| invalid("expected flat SVG/JSON icon files"))?;
        if !icon.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            || !icon
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            || icon.contains("--")
            || icon.ends_with('-')
            || entry.is_dir()
            || entry.is_symlink()
        {
            return Err(invalid("expected regular kebab-case icon files"));
        }
        // The registry accepts SVGs up to 16 KiB; leave ample room for metadata.
        let limit = match extension {
            "svg" => MAX_SVG_BYTES as u64,
            "json" => MAX_METADATA_BYTES as u64,
            _ => return Err(invalid("expected only SVG and JSON files in icons/")),
        };
        let is_svg = extension == "svg";
        let icon = icon.to_owned();
        let mut bytes = Vec::new();
        (&mut entry)
            .take(limit.min(remaining_bytes) + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| invalid("could not decompress or verify icon file"))?;
        if bytes.len() as u64 > limit {
            return Err(invalid("icon file exceeds the size limit"));
        }
        remaining_bytes = remaining_bytes
            .checked_sub(bytes.len() as u64)
            .ok_or_else(|| invalid("archive exceeds the total inflated byte limit"))?;
        if is_svg {
            svgs.insert(icon, bytes);
        } else {
            let data = serde_json::from_slice(&bytes).map_err(|error| {
                ImportLucideError::InvalidMetadata {
                    icon: icon.clone(),
                    reason: format!(
                        "invalid metadata at line {}, column {}",
                        error.line(),
                        error.column()
                    ),
                }
            })?;
            metadata.insert(icon, data);
        }
    }
    if svgs.is_empty() && metadata.is_empty() {
        return Err(ImportLucideError::MissingIconsDir);
    }
    if outside_icons {
        return Err(invalid("archive contains files outside icons/"));
    }
    Ok(IconSources { svgs, metadata })
}

fn check_version(version: &str) -> Result<(), ImportLucideError> {
    if version == LUCIDE_VERSION {
        Ok(())
    } else {
        Err(ImportLucideError::WrongVersion {
            found: version.to_owned(),
        })
    }
}

fn zed_svg_names(zed_dir: &Path) -> Result<BTreeSet<String>, ImportLucideError> {
    let mut names = BTreeSet::new();
    let log_zed_error = |error: &io::Error| {
        log::error!(
            "could not read the bundled Zed icons at {}: {error}",
            zed_dir.display()
        );
    };
    for entry in fs::read_dir(zed_dir).inspect_err(log_zed_error)? {
        let entry = entry.inspect_err(log_zed_error)?;
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "svg") {
            continue;
        }
        if !entry.file_type().inspect_err(log_zed_error)?.is_file() {
            return Err(ImportLucideError::InvalidZedSource {
                path,
                reason: "expected a regular .svg file",
            });
        }
        let filename =
            entry
                .file_name()
                .into_string()
                .map_err(|_| ImportLucideError::InvalidZedSource {
                    path,
                    reason: "expected a UTF-8 SVG filename",
                })?;
        names.insert(filename);
    }
    for keycap in KEYCAPS {
        let filename = format!("{keycap}.svg");
        if !names.contains(&filename) {
            return Err(ImportLucideError::InvalidZedSource {
                path: zed_dir.join(filename),
                reason: "required Zed keycap is missing",
            });
        }
    }
    Ok(names)
}

fn convert_archive(
    sources: IconSources,
    zed: &BTreeSet<String>,
) -> Result<(BTreeMap<String, String>, ImportedLucide), ImportLucideError> {
    let IconSources { svgs, metadata } = sources;
    let aliases: BTreeSet<_> = metadata
        .values()
        .flat_map(|data| data.aliases.iter().map(|alias| alias.name.as_str()))
        .collect();
    if let Some(icon) = metadata.keys().find(|icon| !svgs.contains_key(*icon)) {
        return Err(ImportLucideError::InvalidMetadata {
            icon: icon.clone(),
            reason: "missing SVG".to_owned(),
        });
    }
    let mut files = BTreeMap::new();
    let mut counts = ImportedLucide::default();
    for (icon, svg) in svgs {
        let data = metadata.get(&icon);
        if data.is_none() && !aliases.contains(icon.as_str()) {
            return Err(ImportLucideError::InvalidMetadata {
                icon,
                reason: "missing metadata for canonical icon".to_owned(),
            });
        }
        let normalized = normalize(&icon, &svg)?;
        let filename = format!("{}.svg", icon.replace('-', "_"));
        match data {
            None => counts.aliases += 1,
            Some(data) if data.deprecated => counts.deprecated += 1,
            Some(_) if ZED_DUPLICATES.contains(&icon.as_str()) => counts.zed_duplicates += 1,
            Some(_) if zed.contains(&filename) => counts.zed_collisions += 1,
            Some(_) => {
                files.insert(filename, normalized);
            }
        }
    }
    counts.converted = files.len();
    Ok((files, counts))
}

fn render_catalog(
    files: &BTreeMap<String, String>,
    zed: &BTreeSet<String>,
) -> Result<String, ImportLucideError> {
    let sources: BTreeMap<_, _> = files
        .keys()
        .map(|name| (name, "lucide"))
        .chain(zed.iter().map(|name| (name, "icons")))
        .collect();

    let mut catalog = String::from(
        "// Generated by `cargo xtask import-lucide <archive>`. Do not edit.\n\nicon_catalog! {\n    icons {\n",
    );
    let mut variants = BTreeSet::new();
    for (filename, source) in sources {
        let stem = filename.strip_suffix(".svg").expect("SVG filenames");
        if source == "icons" && KEYCAPS.contains(&stem) {
            continue;
        }
        if !stem.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            || stem.split('_').any(|word| {
                word.is_empty()
                    || !word
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
            })
        {
            return Err(ImportLucideError::InvalidArchive(format!(
                "{filename} is not a snake_case SVG filename"
            )));
        }
        let mut variant = String::new();
        for word in stem.split('_') {
            let mut letters = word.chars();
            if let Some(first) = letters.next() {
                variant.push(first.to_ascii_uppercase());
                variant.push_str(letters.as_str());
            }
        }
        if variant == "Self" || !variants.insert(variant.clone()) {
            return Err(ImportLucideError::InvalidArchive(format!(
                "{filename} has an invalid or duplicate icon variant {variant:?}"
            )));
        }
        writeln!(catalog, "        {variant}, {stem:?}, {source:?};").unwrap();
    }
    catalog.push_str("    }\n    keycaps {\n");
    for keycap in KEYCAPS {
        writeln!(catalog, "        {keycap:?};").unwrap();
    }
    catalog.push_str("    }\n}\n");
    Ok(catalog)
}

fn normalize(icon: &str, bytes: &[u8]) -> Result<String, ImportLucideError> {
    let invalid = |reason: &str| ImportLucideError::InvalidSvg {
        icon: icon.to_owned(),
        reason: reason.to_owned(),
    };
    let svg = std::str::from_utf8(bytes).map_err(|_| invalid("expected UTF-8"))?;
    let doc = Document::parse(svg).map_err(|error| invalid(&error.to_string()))?;
    let root = doc.root_element();
    for node in root.descendants().filter(roxmltree::Node::is_element) {
        if matches!(node.tag_name().name(), "image" | "feImage")
            || node
                .attributes()
                .any(|attr| attr.name() == "href" && !attr.value().trim().starts_with('#'))
        {
            return Err(ImportLucideError::ExternalResource {
                icon: icon.to_owned(),
            });
        }
    }

    if !root.has_tag_name((SVG_NAMESPACE, "svg"))
        || root.attributes().len() != LUCIDE_ROOT_ATTRIBUTES.len()
        || LUCIDE_ROOT_ATTRIBUTES
            .iter()
            .any(|&(name, value)| root.attribute(name) != Some(value))
        || root
            .namespaces()
            .any(|namespace| namespace.name().is_some())
    {
        return Err(invalid("expected the exact 24×24 Lucide SVG root"));
    }

    let mut output = String::from(SVG_START);
    for shape in root.children() {
        if shape.is_comment()
            || shape.is_text() && shape.text().is_some_and(|t| t.trim().is_empty())
        {
            continue;
        }
        let tag = shape.tag_name();
        let geometry = match tag.name() {
            "path" => &["d"][..],
            "circle" => &["cx", "cy", "r"],
            "rect" => &["width", "height", "x", "y", "rx", "ry"],
            "line" => &["x1", "y1", "x2", "y2"],
            "ellipse" => &["cx", "cy", "rx", "ry"],
            "polyline" => &["points"],
            _ => return Err(invalid("expected a Lucide shape element")),
        };
        // Keep the original shape slices so path data and attributes stay intact.
        let source = &svg[shape.range()];
        let source_tag = source[1..].split([' ', '\t', '\r', '\n', '/', '>']).next();
        if tag.namespace() != Some(SVG_NAMESPACE)
            || source_tag != Some(tag.name())
            || shape
                .children()
                .any(|child| !child.is_text() || child.text().is_some_and(|t| !t.trim().is_empty()))
            || shape.attributes().any(|attr| {
                attr.namespace().is_some()
                    || !(geometry.contains(&attr.name())
                        || attr.name() == "fill" && attr.value() == "currentColor")
            })
        {
            return Err(invalid("unsupported Lucide shape structure or attributes"));
        }
        output.push_str(&source.replace("\r\n", "\n").replace('\r', "\n"));
    }
    if output.len() == SVG_START.len() {
        return Err(invalid("SVG contains no shapes"));
    }
    output.push_str("</g></svg>\n");
    if output.len() > MAX_SVG_BYTES {
        return Err(invalid("converted SVG exceeds the 16 KiB size limit"));
    }
    Ok(output)
}

fn publish(
    out_dir: &Path,
    files: BTreeMap<String, String>,
    catalog: Option<(&Path, String)>,
) -> io::Result<()> {
    fs::create_dir_all(out_dir)?;
    let mut staging = Staging::new(out_dir, "import-lucide")?;
    for (name, svg) in &files {
        fs::write(staging.path.join(name), svg)?;
    }
    let staged_catalog = staging.path.join("catalog.rs");
    if let Some((_, source)) = &catalog {
        fs::write(&staged_catalog, source)?;
    }

    let mut stale = Vec::new();
    for entry in fs::read_dir(out_dir)? {
        let entry = entry?;
        let path = entry.path();
        let keep = entry
            .file_name()
            .to_str()
            .is_some_and(|name| files.contains_key(name));
        if !keep && path.extension().is_some_and(|ext| ext == "svg") && !entry.file_type()?.is_dir()
        {
            stale.push(path);
        }
    }
    for name in files.keys() {
        staging
            .publish(&staging.path.join(name), &out_dir.join(name))
            .map_err(io::Error::other)?;
    }
    for path in stale {
        staging.remove_file(&path).map_err(io::Error::other)?;
    }
    if let Some((path, _)) = catalog {
        staging
            .publish(&staged_catalog, path)
            .map_err(io::Error::other)?;
    }
    staging.close(true);
    Ok(())
}
