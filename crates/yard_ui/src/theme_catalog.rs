pub(crate) mod vscode;

use gpui::{App, Global, Hsla, SharedString};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};
use theme::{Appearance, Theme, ThemeRegistry};

use crate::colors::parse_hex;

pub(crate) enum Format<'a> {
    Zed(&'a [Value]),
    VsCode,
    Unknown,
}

impl<'a> Format<'a> {
    pub fn classify(document: &'a Value) -> Self {
        if document["name"].is_string()
            && let Some(themes) = document["themes"].as_array()
        {
            Self::Zed(themes)
        } else if document.get("colors").is_some() || document.get("include").is_some() {
            Self::VsCode
        } else {
            Self::Unknown
        }
    }
}

// Source order is precedence order. Extension contributions will fall between
// the bundled and user sources.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Source {
    Bundled,
    UserFile(PathBuf),
}

pub(crate) type YardColors = BTreeMap<String, Hsla>;

pub(crate) struct ThemeEntry {
    pub theme: Arc<Theme>,
    pub high_contrast: bool,
    pub yard_colors: YardColors,
}

impl ThemeEntry {
    pub fn new(theme: Theme, high_contrast: bool, yard_colors: YardColors) -> Self {
        Self {
            theme: Arc::new(theme),
            high_contrast,
            yard_colors,
        }
    }
}

#[derive(Default)]
pub(crate) struct Catalog(HashMap<SharedString, BTreeMap<Source, Arc<ThemeEntry>>>);

impl Global for Catalog {}

impl Catalog {
    pub fn insert(cx: &mut App, source: Source, entries: Vec<ThemeEntry>) {
        let registry = ThemeRegistry::global(cx);
        let catalog = cx.default_global::<Self>();
        let mut published = Vec::new();
        for entry in entries {
            let by_source = catalog.0.entry(entry.theme.name.clone()).or_default();
            if by_source
                .last_key_value()
                .is_none_or(|(winner, _)| *winner <= source)
            {
                published.push(entry.theme.as_ref().clone());
            }
            by_source.insert(source.clone(), Arc::new(entry));
        }
        registry.insert_themes(published);
    }

    pub fn get(cx: &App, name: &str) -> Option<Arc<ThemeEntry>> {
        let (_, entry) = cx.global::<Self>().0.get(name)?.last_key_value()?;
        Some(entry.clone())
    }

    pub fn bundled_base(cx: &App, appearance: Appearance) -> Option<&Theme> {
        let name = match appearance {
            Appearance::Dark => "One Dark",
            Appearance::Light => "One Light",
        };
        Some(
            cx.global::<Self>()
                .0
                .get(name)?
                .get(&Source::Bundled)?
                .theme
                .as_ref(),
        )
    }
}

#[derive(Default)]
pub(crate) struct Warnings(HashSet<(PathBuf, String)>);

impl Warnings {
    pub fn warn(&mut self, file: &Path, reason: impl Into<String>) {
        let reason = reason.into();
        if self.0.insert((file.to_owned(), reason.clone())) {
            log::warn!("the theme file {} cannot be read: {reason}", file.display());
        }
    }

    pub fn invalid_color(&mut self, file: &Path, section: &str, key: &str) {
        let reason = format!("invalid color for {section} key {key:?}");
        if self.0.insert((file.to_owned(), reason.clone())) {
            log::warn!("the theme file {} has an {reason}", file.display());
        }
    }
}

pub(crate) fn overlay_yard_colors(
    colors: &mut YardColors,
    document: &Value,
    file: &Path,
    warnings: &mut Warnings,
) {
    let Some(section) = document.get("yard.colors") else {
        return;
    };
    let Some(entries) = section.as_object() else {
        warnings.warn(file, "yard.colors must be an object");
        return;
    };
    for (key, value) in entries {
        match value.as_str() {
            Some("default") => {
                colors.remove(key);
            }
            value => {
                if let Some(color) = value.and_then(parse_hex) {
                    colors.insert(key.clone(), color);
                } else {
                    warnings.invalid_color(file, "yard.colors", key);
                }
            }
        }
    }
}
