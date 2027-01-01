mod asset;
pub(crate) mod vscode;

pub(crate) use asset::bundled_vscode;
#[cfg(feature = "test-support")]
pub use asset::load_bundled_vscode_for_test;
pub use asset::{ThemeAsset, register_theme_asset};

use gpui::{App, Global, Hsla, SharedString};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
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

// Source order is precedence order.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Source {
    Bundled,
    Extension(usize),
    UserFile(PathBuf),
}

pub(crate) type YardColors = BTreeMap<String, Hsla>;

#[derive(PartialEq)]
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
pub(crate) struct Catalog {
    entries: HashMap<SharedString, BTreeMap<Source, Arc<ThemeEntry>>>,
    pub extension_registration_closed: bool,
}

impl Global for Catalog {}

impl Catalog {
    pub fn insert(cx: &mut App, source: Source, entries: Vec<ThemeEntry>) {
        Self::update(cx, [(source, entries)], false);
    }

    pub fn replace(cx: &mut App, changes: impl IntoIterator<Item = (Source, Vec<ThemeEntry>)>) {
        Self::update(cx, changes, true);
    }

    fn update(
        cx: &mut App,
        changes: impl IntoIterator<Item = (Source, Vec<ThemeEntry>)>,
        replace: bool,
    ) {
        let registry = ThemeRegistry::global(cx);
        let catalog = cx.default_global::<Self>();
        let mut previous = BTreeMap::new();
        for (source, entries) in changes {
            let mut affected: BTreeSet<_> = entries
                .iter()
                .map(|entry| entry.theme.name.clone())
                .collect();
            if replace {
                affected.extend(
                    catalog
                        .entries
                        .iter()
                        .filter(|(_, by_source)| by_source.contains_key(&source))
                        .map(|(name, _)| name.clone()),
                );
            }
            for name in affected {
                let by_source = catalog.entries.entry(name.clone()).or_default();
                previous
                    .entry(name)
                    .or_insert_with(|| by_source.last_key_value().map(|(_, entry)| entry.clone()));
                if replace {
                    by_source.remove(&source);
                }
            }
            for entry in entries {
                catalog.add(source.clone(), entry);
            }
        }
        let mut removed = Vec::new();
        let mut published = Vec::new();
        for (name, previous) in previous {
            let by_source = catalog.entries.get_mut(&name).expect("affected theme");
            match (previous, by_source.last_entry()) {
                (Some(previous), Some(mut current)) if previous == *current.get() => {
                    current.insert(previous);
                }
                (_, Some(current)) => published.push(current.get().theme.as_ref().clone()),
                (previous, None) => {
                    catalog.entries.remove(&name);
                    if previous.is_some() {
                        removed.push(name);
                    }
                }
            }
        }
        if !removed.is_empty() {
            registry.remove_user_themes(&removed);
        }
        if !published.is_empty() {
            registry.insert_themes(published);
        }
    }

    pub fn add(&mut self, source: Source, entry: ThemeEntry) {
        self.entries
            .entry(entry.theme.name.clone())
            .or_default()
            .insert(source, Arc::new(entry));
    }

    pub fn get(cx: &App, name: &str) -> Option<Arc<ThemeEntry>> {
        cx.global::<Self>().lookup(name)
    }

    pub fn lookup(&self, name: &str) -> Option<Arc<ThemeEntry>> {
        Some(self.entries.get(name)?.last_key_value()?.1.clone())
    }

    pub fn bundled_base(cx: &App, appearance: Appearance) -> Option<Arc<ThemeEntry>> {
        cx.global::<Self>().base_for(appearance)
    }

    pub fn base_for(&self, appearance: Appearance) -> Option<Arc<ThemeEntry>> {
        let name = match appearance {
            Appearance::Dark => "One Dark",
            Appearance::Light => "One Light",
        };
        self.bundled(name)
    }

    pub fn bundled_high_contrast(&self, appearance: Appearance) -> Option<Arc<ThemeEntry>> {
        let name = match appearance {
            Appearance::Dark => "Dark High Contrast",
            Appearance::Light => "Light High Contrast",
        };
        self.bundled(name)
    }

    fn bundled(&self, name: &str) -> Option<Arc<ThemeEntry>> {
        self.entries.get(name)?.get(&Source::Bundled).cloned()
    }
}

pub(crate) fn low_contrast(theme: &Theme) -> Option<f32> {
    let background = theme.styles.colors.background;
    let text = background.blend(theme.styles.colors.text);
    let ratio = ui::utils::calculate_contrast_ratio(text, background);
    (ratio < 4.5).then_some(ratio)
}

pub(crate) type WarningKey = (PathBuf, String);

#[derive(Default)]
pub(crate) struct Warnings {
    messages: BTreeMap<WarningKey, String>,
    pub unused: BTreeSet<(PathBuf, String)>,
}

pub(crate) fn log_unused(keys: BTreeSet<(PathBuf, String)>) {
    for (file, key) in keys {
        tracing::debug!(file = %file.display(), %key, "unused Zed theme key");
    }
}

impl Warnings {
    pub fn warn(&mut self, file: &Path, reason: impl Into<String>) {
        let reason = reason.into();
        let message = format!("the theme file {} cannot be read: {reason}", file.display());
        self.messages.insert((file.to_owned(), reason), message);
    }

    pub fn invalid_color(&mut self, file: &Path, section: &str, key: &str) {
        let reason = format!("invalid color for {section} key {key:?}");
        let message = format!("the theme file {} has an {reason}", file.display());
        self.messages.insert((file.to_owned(), reason), message);
    }

    pub fn low_contrast(&mut self, file: &Path, name: &str, ratio: f32) {
        let tenths = (ratio * 10.).floor() as u32;
        let reason = format!(
            "the text of theme \"{name}\" has a contrast of {}.{}:1 on its background, under 4.5:1",
            tenths / 10,
            tenths % 10
        );
        let message = format!(
            "the theme file {} is hard to read: {reason}",
            file.display()
        );
        self.messages.insert((file.to_owned(), reason), message);
    }

    pub fn emit(self, level: log::Level) {
        self.emit_once(level, &mut BTreeSet::new());
    }

    pub fn into_entries(self) -> BTreeMap<WarningKey, String> {
        self.messages
    }

    pub fn emit_once(self, level: log::Level, seen: &mut BTreeSet<WarningKey>) {
        log_unused(self.unused);
        for (key, message) in self.messages {
            if seen.insert(key) {
                log::log!(level, "{message}");
            }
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
