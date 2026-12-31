use gpui::{Hsla, Refineable, SharedString};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    sync::Arc,
};
use theme::{Appearance, Theme, ThemeColorsRefinement};

use super::{Format, ThemeEntry, Warnings, YardColors, overlay_yard_colors};
use crate::colors::parse_hex;

const MAX_INCLUDE_DEPTH: usize = 8;

struct Mapping {
    primary: &'static str,
    fallback: Option<&'static str>,
    set: fn(&mut ThemeColorsRefinement, Hsla),
}

macro_rules! workbench_colors {
    ($($field:ident => $primary:literal $(or $fallback:literal)?),+ $(,)?) => {
        const MAPPINGS: &[Mapping] = &[$(Mapping {
            primary: $primary,
            fallback: [$( $fallback )?].first().copied(),
            set: |colors, value| colors.$field = Some(value),
        }),+];
    };
}

workbench_colors!(
    text => "foreground" or "editor.foreground",
    text_disabled => "disabledForeground",
    text_muted => "descriptionForeground",
    text_placeholder => "input.placeholderForeground",
    icon => "icon.foreground",
    text_accent => "textLink.foreground",
    link_text_hover => "textLink.activeForeground",
    background => "editor.background",
    editor_background => "editor.background",
    editor_foreground => "editor.foreground",
    panel_background => "sideBar.background" or "panel.background",
    surface_background => "panel.background",
    elevated_surface_background => "dropdown.background" or "quickInput.background",
    element_background => "checkbox.background" or "input.background",
    element_hover => "list.hoverBackground",
    ghost_element_hover => "list.hoverBackground",
    element_selected => "list.activeSelectionBackground",
    ghost_element_selected => "list.activeSelectionBackground",
    element_selection_background => "list.inactiveSelectionBackground",
    drop_target_background => "list.dropBackground",
    border_focused => "focusBorder" or "contrastActiveBorder",
    border_selected => "contrastActiveBorder",
    border_variant => "contrastBorder" or "panel.border",
    border => "panel.border",
    status_bar_background => "statusBar.background",
    title_bar_background => "titleBar.activeBackground",
    title_bar_inactive_background => "titleBar.inactiveBackground",
    toolbar_background => "breadcrumb.background",
    tab_bar_background => "editorGroupHeader.tabsBackground",
    tab_active_background => "tab.activeBackground",
    tab_inactive_background => "tab.inactiveBackground",
    pane_group_border => "editorGroup.border",
    scrollbar_thumb_background => "scrollbarSlider.background",
    scrollbar_thumb_hover_background => "scrollbarSlider.hoverBackground",
    scrollbar_thumb_active_background => "scrollbarSlider.activeBackground",
);

const PART_COLORS: &[(&str, &str)] = &[
    ("activityBar.background", "yard.activity-bar-background"),
    ("activityBar.border", "yard.activity-bar-border"),
    ("sideBar.background", "yard.side-bar-background"),
    ("sideBar.border", "yard.side-bar-border"),
];

#[derive(Default)]
pub(crate) struct WorkbenchTheme {
    kind: Kind,
    colors: BTreeMap<String, Hsla>,
    ignored: BTreeSet<String>,
    yard_colors: YardColors,
}

#[derive(Default)]
enum Kind {
    #[default]
    Dark,
    Light,
    HighContrastDark,
    HighContrastLight,
}

impl WorkbenchTheme {
    pub fn appearance(&self) -> Appearance {
        match self.kind {
            Kind::Dark | Kind::HighContrastDark => Appearance::Dark,
            Kind::Light | Kind::HighContrastLight => Appearance::Light,
        }
    }

    pub fn set_appearance(&mut self, appearance: Appearance) {
        self.kind = match (appearance, &self.kind) {
            (Appearance::Dark, Kind::HighContrastDark | Kind::HighContrastLight) => {
                Kind::HighContrastDark
            }
            (Appearance::Light, Kind::HighContrastDark | Kind::HighContrastLight) => {
                Kind::HighContrastLight
            }
            (Appearance::Dark, _) => Kind::Dark,
            (Appearance::Light, _) => Kind::Light,
        };
    }

    pub fn set_high_contrast(&mut self) {
        self.kind = match self.appearance() {
            Appearance::Dark => Kind::HighContrastDark,
            Appearance::Light => Kind::HighContrastLight,
        };
    }

    pub fn into_entry(mut self, name: &str, base: &Theme) -> (ThemeEntry, usize) {
        let mut theme = base.clone();
        theme.id = format!("vscode:{name}");
        theme.name = SharedString::from(name.to_owned());
        let mut colors = ThemeColorsRefinement::default();
        for mapping in MAPPINGS {
            let value = self
                .colors
                .get(mapping.primary)
                .or_else(|| self.colors.get(mapping.fallback?));
            if let Some(&color) = value {
                (mapping.set)(&mut colors, color);
            }
        }
        crate::theming::themes::derive_colors(&mut colors, &theme.styles.player);
        theme.styles.colors.refine(&colors);
        // Panel overlays use list hover. Tint controls only after that derivation
        // and after missing surface and text colors have come from the base.
        if let Some(fill) = colors.element_background {
            let palette = &mut theme.styles.colors;
            let fill = palette.surface_background.alpha(1.).blend(fill);
            palette.element_background = fill;
            palette.element_hover = fill.blend(palette.text.alpha(0.04));
            palette.element_active = fill.blend(palette.text.alpha(0.08));
        }
        for &(source, token) in PART_COLORS {
            if let Some(&color) = self.colors.get(source) {
                self.yard_colors.entry(token.to_owned()).or_insert(color);
            }
        }
        let high_contrast = matches!(self.kind, Kind::HighContrastDark | Kind::HighContrastLight);
        (
            ThemeEntry::new(theme, high_contrast, self.yard_colors),
            self.ignored.len(),
        )
    }

    pub(super) fn overlay(&mut self, document: &Value, file: &Path, warnings: &mut Warnings) {
        if let Some(kind) = document.get("type") {
            match kind.as_str() {
                Some("dark") => self.kind = Kind::Dark,
                Some("light") => self.kind = Kind::Light,
                Some("hc-black") => self.kind = Kind::HighContrastDark,
                Some("hc-light") => self.kind = Kind::HighContrastLight,
                _ => warnings.warn(file, "invalid VS Code theme type"),
            }
        }
        if let Some(colors) = document["colors"].as_object() {
            for (id, value) in colors {
                let mapped = MAPPINGS
                    .iter()
                    .any(|mapping| mapping.primary == id || mapping.fallback == Some(id.as_str()))
                    || PART_COLORS.iter().any(|(source, _)| source == id);
                match (mapped, value.as_str()) {
                    (true, Some("default")) => {
                        self.colors.remove(id);
                    }
                    (true, value) => {
                        if let Some(color) = value.and_then(parse_hex) {
                            self.colors.insert(id.clone(), color);
                        } else {
                            warnings.invalid_color(file, "colors", id);
                        }
                    }
                    (false, Some("default")) => {
                        self.ignored.remove(id);
                    }
                    (false, _) => {
                        self.ignored.insert(id.clone());
                    }
                }
            }
        }
        overlay_yard_colors(&mut self.yard_colors, document, file, warnings);
    }
}

pub(crate) fn parse_document(bytes: &[u8]) -> Result<Value, String> {
    serde_json_lenient::from_slice(bytes).map_err(|error| {
        format!(
            "invalid JSON at line {} column {}",
            error.line(),
            error.column()
        )
    })
}

pub(crate) fn load(
    root: &Path,
    file: &Path,
    document: &Value,
    warnings: &mut Warnings,
    read_include: impl FnMut(&Path) -> Result<(PathBuf, Arc<[u8]>), String>,
) -> Option<WorkbenchTheme> {
    let mut reader = Reader {
        root,
        chain: Vec::new(),
        warnings,
        read_include,
    };
    reader.resolve(file, document)
}

struct Reader<'a, Read> {
    root: &'a Path,
    chain: Vec<PathBuf>,
    warnings: &'a mut Warnings,
    read_include: Read,
}

impl<Read> Reader<'_, Read>
where
    Read: FnMut(&Path) -> Result<(PathBuf, Arc<[u8]>), String>,
{
    fn resolve(&mut self, path: &Path, document: &Value) -> Option<WorkbenchTheme> {
        let file = path.strip_prefix(self.root).unwrap_or(path);
        if document
            .get("colors")
            .is_some_and(|colors| !colors.is_object())
        {
            self.warnings.warn(file, "colors must be an object");
            return None;
        }
        let mut theme = if let Some(include) = document.get("include") {
            if self.chain.len() == MAX_INCLUDE_DEPTH {
                let entry = self.chain[0]
                    .strip_prefix(self.root)
                    .unwrap_or(&self.chain[0]);
                self.warnings
                    .warn(entry, "VS Code theme include depth exceeds 8");
                return None;
            }
            let Some(include) = include.as_str().map(Path::new).filter(|path| {
                !path.as_os_str().is_empty()
                    && !path.components().any(|component| {
                        matches!(component, Component::RootDir | Component::Prefix(_))
                    })
            }) else {
                self.warnings
                    .warn(file, "VS Code theme include must be a relative path");
                return None;
            };
            self.chain.push(path.to_owned());
            let inherited = self.read_include(path, include);
            self.chain.pop();
            inherited?
        } else {
            WorkbenchTheme::default()
        };
        theme.overlay(document, file, self.warnings);
        Some(theme)
    }

    fn read_include(&mut self, path: &Path, include: &Path) -> Option<WorkbenchTheme> {
        let file = path.strip_prefix(self.root).unwrap_or(path);
        let target = path.parent()?.join(include);
        let (target, bytes) = match (self.read_include)(&target) {
            Ok(target) => target,
            Err(error) => {
                self.warnings.warn(file, error);
                return None;
            }
        };
        if self.chain.contains(&target) {
            let entry = self.chain[0]
                .strip_prefix(self.root)
                .unwrap_or(&self.chain[0]);
            self.warnings.warn(entry, "VS Code theme include cycle");
            return None;
        }
        let target_file = target.strip_prefix(self.root).unwrap_or(&target);
        let document = match parse_document(&bytes) {
            Ok(document) if matches!(Format::classify(&document), Format::VsCode) => document,
            Ok(_) => {
                self.warnings
                    .warn(target_file, "included file is not a VS Code theme");
                return None;
            }
            Err(error) => {
                self.warnings.warn(target_file, error);
                return None;
            }
        };
        self.resolve(&target, &document)
    }
}
