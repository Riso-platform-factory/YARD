//! Imports the pinned Lucide release into YARD's 16×16 icon grid.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use roxmltree::Document;
use serde::Deserialize;
use zip::ZipArchive;

use super::bundle::{Staging, repository};

pub const LUCIDE_VERSION: &str = "1.89.0";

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
    InvalidArchive(String),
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
            Self::InvalidArchive(reason) => write!(f, "invalid Lucide archive: {reason}"),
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

/// Validates the complete input before publishing any changes to the output.
pub fn import_lucide(archive: &Path, out_dir: &Path) -> Result<ImportedLucide, ImportLucideError> {
    let _span = tracing::info_span!("import-lucide").entered();
    match convert_archive(archive) {
        Ok((files, counts)) => {
            if let Err(error) = publish(out_dir, files) {
                log::error!("could not publish Lucide icons: {error}");
                return Err(error.into());
            }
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

struct IconSources {
    svgs: BTreeMap<String, Vec<u8>>,
    metadata: BTreeMap<String, Metadata>,
}

fn read_archive(path: &Path) -> Result<IconSources, ImportLucideError> {
    let invalid = |reason: &str| ImportLucideError::InvalidArchive(reason.to_owned());
    let file = File::open(path).inspect_err(|error| {
        log::error!(
            "could not read the Lucide archive {}: {error}",
            path.display()
        );
    })?;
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
            if first == "icons" {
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

fn convert_archive(
    path: &Path,
) -> Result<(BTreeMap<String, String>, ImportedLucide), ImportLucideError> {
    let IconSources { svgs, metadata } = read_archive(path)?;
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
    let mut zed = BTreeSet::from(["ellipsis.svg".into()]);
    let zed_dir = repository().join("crates/yard_ui/assets/icons");
    let log_zed_error = |error: &io::Error| {
        log::error!(
            "could not read the bundled Zed icons at {}: {error}",
            zed_dir.display()
        );
    };
    for entry in fs::read_dir(&zed_dir).inspect_err(log_zed_error)? {
        let entry = entry.inspect_err(log_zed_error)?;
        if entry.path().extension().is_some_and(|ext| ext == "svg") {
            zed.insert(entry.file_name());
        }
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
            Some(_) if zed.contains(std::ffi::OsStr::new(&filename)) => counts.zed_collisions += 1,
            Some(_) => {
                files.insert(filename, normalized);
            }
        }
    }
    counts.converted = files.len();
    Ok((files, counts))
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

fn publish(out_dir: &Path, files: BTreeMap<String, String>) -> io::Result<()> {
    fs::create_dir_all(out_dir)?;
    let mut staging = Staging::new(out_dir, "import-lucide")?;
    for (name, svg) in &files {
        fs::write(staging.path.join(name), svg)?;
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
    staging.close(true);
    Ok(())
}
