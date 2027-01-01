use gpui::App;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use super::{Catalog, Format, Source, ThemeEntry, WarningKey, Warnings, low_contrast, vscode};
use crate::{ThemeAppearance, theming::themes::family};

/// A theme and its optional VS Code includes, compiled into an extension.
pub struct ThemeAsset {
    format: AssetFormat,
    bytes: &'static [u8],
}

enum AssetFormat {
    Zed,
    VsCode {
        name: &'static str,
        appearance: Option<ThemeAppearance>,
        includes: BTreeMap<PathBuf, &'static [u8]>,
    },
}

impl ThemeAsset {
    /// Uses the names and appearances declared in a Zed theme family.
    pub fn zed(bytes: &'static [u8]) -> Self {
        Self {
            format: AssetFormat::Zed,
            bytes,
        }
    }

    /// Gives a VS Code theme a public name independent of its embedded file.
    pub fn vscode(name: &'static str, bytes: &'static [u8]) -> Self {
        Self {
            format: AssetFormat::VsCode {
                name,
                appearance: None,
                includes: BTreeMap::new(),
            },
            bytes,
        }
    }

    /// Overrides the appearance of a VS Code theme.
    pub fn appearance(mut self, appearance: ThemeAppearance) -> Self {
        if let AssetFormat::VsCode {
            appearance: slot, ..
        } = &mut self.format
        {
            *slot = Some(appearance);
        }
        self
    }

    /// Supplies a VS Code include by its path relative to the embedded theme.
    pub fn include(mut self, path: &str, bytes: &'static [u8]) -> Self {
        if let AssetFormat::VsCode { includes, .. } = &mut self.format
            && let Some(path) = embedded_path(Path::new(path))
        {
            includes.insert(path, bytes);
        }
        self
    }
}

fn embedded_path(path: &Path) -> Option<PathBuf> {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => result.push(part),
            Component::CurDir => {}
            Component::ParentDir if result.pop() => {}
            _ => return None,
        }
    }
    Some(result)
}

pub(super) fn load_embedded(
    file: &Path,
    bytes: &[u8],
    warnings: &mut Warnings,
    get: impl Fn(&Path) -> Option<&'static [u8]>,
) -> Option<vscode::WorkbenchTheme> {
    let document = match vscode::parse_document(bytes) {
        Ok(document) if matches!(Format::classify(&document), Format::VsCode) => document,
        Ok(_) => {
            warnings.warn(file, "not a VS Code theme");
            return None;
        }
        Err(error) => {
            warnings.warn(file, error);
            return None;
        }
    };
    vscode::load(Path::new(""), file, &document, warnings, |path| {
        let path = embedded_path(path).ok_or("VS Code theme include escapes the embedded theme")?;
        let bytes = get(&path).ok_or("VS Code theme include is not an embedded asset")?;
        Ok((path, Arc::from(bytes)))
    })
}

/// Adds an embedded extension contribution at its application's registration order.
/// Called by `yard_shell::Extension::register_theme`.
#[doc(hidden)]
pub fn register_theme_asset(cx: &mut App, extension: &str, order: usize, asset: ThemeAsset) {
    let _register = tracing::info_span!("theme-register", extension).entered();
    if cx.global::<Catalog>().extension_registration_closed {
        tracing::info!("theme registration is closed");
        return;
    }
    let span = tracing::info_span!(
        "theme-load",
        source = "extension",
        count = tracing::field::Empty
    );
    let _load = span.enter();
    let mut warnings = Warnings::default();
    let (file, entries, ignored) = match asset.format {
        AssetFormat::Zed => {
            let file = Path::new(extension);
            let entries = match vscode::parse_document(asset.bytes) {
                Ok(document) => match Format::classify(&document) {
                    Format::Zed(entries) => family(entries, file, &mut warnings),
                    _ => {
                        warnings.warn(file, "not a Zed theme family");
                        Vec::new()
                    }
                },
                Err(error) => {
                    warnings.warn(file, error);
                    Vec::new()
                }
            };
            (file, entries, 0)
        }
        AssetFormat::VsCode {
            name,
            appearance,
            includes,
        } => {
            let file = Path::new("<theme>");
            let mut entries = Vec::new();
            let mut ignored = 0;
            if let Some(mut parsed) = load_embedded(file, asset.bytes, &mut warnings, |path| {
                includes.get(path).copied()
            }) {
                if let Some(appearance) = appearance {
                    parsed.set_appearance(appearance.to_internal());
                }
                if let Some(base) = Catalog::bundled_base(cx, parsed.appearance()) {
                    let (entry, count) = parsed.into_entry(name, &base.theme);
                    entries.push(entry);
                    ignored = count;
                } else {
                    log::error!("the bundled base theme for {name} is unavailable");
                }
            }
            (file, entries, ignored)
        }
    };
    for entry in &entries {
        if let Some(ratio) = low_contrast(&entry.theme) {
            warnings.low_contrast(file, &entry.theme.name, ratio);
        }
    }
    warnings.emit(log::Level::Warn);
    let count = entries.len();
    Catalog::insert(cx, Source::Extension(order), entries);
    span.record("count", count);
    tracing::debug!(count, ignored, "extension themes loaded");
}

fn bundled_bytes(path: &Path) -> Option<&'static [u8]> {
    macro_rules! bundled {
        ($($file:literal),+ $(,)?) => {
            match path.to_str() {
                $(Some($file) => Some(include_bytes!(concat!("../../assets/themes/vscode/", $file)).as_slice()),)+
                _ => None,
            }
        };
    }
    bundled!(
        "dark_plus.json",
        "light_plus.json",
        "dark_modern.json",
        "light_modern.json",
        "hc_black.json",
        "hc_light.json",
        "dark_vs.json",
        "light_vs.json",
    )
}

fn load_bundled_asset(
    cx: &App,
    file: &Path,
    name: &str,
    bytes: &[u8],
    appearance: Option<(ThemeAppearance, bool)>,
    seen: &mut BTreeSet<WarningKey>,
) -> Option<(ThemeEntry, usize)> {
    let mut warnings = Warnings::default();
    let Some(mut parsed) = load_embedded(file, bytes, &mut warnings, bundled_bytes) else {
        warnings.emit(log::Level::Error);
        return None;
    };
    if let Some((appearance, contrast)) = appearance {
        parsed.set_appearance(appearance.to_internal());
        if contrast {
            parsed.set_high_contrast();
            let overrides: Value = serde_json::from_str(include_str!(
                "../../assets/themes/vscode/yard-hc-overrides.json"
            ))
            .expect("valid bundled high-contrast overrides");
            parsed.overlay(
                &overrides[name],
                Path::new("yard-hc-overrides.json"),
                &mut warnings,
            );
        }
    }
    warnings.emit_once(log::Level::Warn, seen);
    let Some(base) = Catalog::bundled_base(cx, parsed.appearance()) else {
        log::error!(
            "the bundled base theme for {} is unavailable",
            file.display()
        );
        return None;
    };
    Some(parsed.into_entry(name, &base.theme))
}

#[cfg(feature = "test-support")]
pub fn load_bundled_vscode_for_test(cx: &mut App, file: &str, name: &str, bytes: &[u8]) {
    let group = tracing::info_span!(
        "theme-load",
        source = "bundled",
        count = tracing::field::Empty
    );
    let _entered = group.enter();
    let asset = load_bundled_asset(cx, Path::new(file), name, bytes, None, &mut BTreeSet::new());
    let (count, ignored) = if let Some((entry, ignored)) = asset {
        Catalog::insert(cx, Source::Bundled, vec![entry]);
        (1, ignored)
    } else {
        (0, 0)
    };
    group.record("count", count);
    tracing::debug!(count, ignored, "bundled VS Code themes loaded");
}

pub(crate) fn bundled_vscode(cx: &App) -> (Vec<ThemeEntry>, usize) {
    let mut seen = BTreeSet::new();
    let mut entries = Vec::new();
    let mut ignored = 0;
    for (file, name, appearance, contrast) in [
        ("dark_plus.json", "Dark+", ThemeAppearance::Dark, false),
        ("light_plus.json", "Light+", ThemeAppearance::Light, false),
        (
            "dark_modern.json",
            "Dark Modern",
            ThemeAppearance::Dark,
            false,
        ),
        (
            "light_modern.json",
            "Light Modern",
            ThemeAppearance::Light,
            false,
        ),
        (
            "hc_black.json",
            "Dark High Contrast",
            ThemeAppearance::Dark,
            true,
        ),
        (
            "hc_light.json",
            "Light High Contrast",
            ThemeAppearance::Light,
            true,
        ),
    ] {
        let file = Path::new(file);
        let Some(bytes) = bundled_bytes(file) else {
            log::error!("could not find the bundled theme {}", file.display());
            continue;
        };
        if let Some((entry, count)) = load_bundled_asset(
            cx,
            file,
            name,
            bytes,
            Some((appearance, contrast)),
            &mut seen,
        ) {
            entries.push(entry);
            ignored += count;
        }
    }
    (entries, ignored)
}
