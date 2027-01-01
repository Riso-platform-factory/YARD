//! Loads the theme files bundled with yard, which are Zed's own, into the
//! theme registry. Without them the registry has only the built-in fallback,
//! whose colors differ from the real themes.
//!
//! A theme file names its colors with dots (`editor.background`); the
//! theme's color tables name them with underscores, so a file is read into
//! them directly.

const ONE: &[u8] = include_bytes!("../../assets/themes/one/one.json");
use gpui::{App, FontStyle, FontWeight, HighlightStyle, Hsla, Refineable, Rgba};
use serde::{Deserialize, Deserializer, de::IgnoredAny};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, path::Path, sync::Arc};
use theme::{
    AccentColors, Appearance, PlayerColor, PlayerColors, StatusColors, StatusColorsRefinement,
    SyntaxTheme, SystemColors, Theme, ThemeColors, ThemeColorsRefinement, ThemeRegistry,
    ThemeStyles,
};

use crate::theme_catalog::{
    Catalog, Format, Source, ThemeEntry, Warnings, YardColors, bundled_vscode, overlay_yard_colors,
};

#[derive(Deserialize, Default)]
#[serde(default)]
struct Style {
    #[serde(deserialize_with = "lenient")]
    accents: Vec<Value>,
    #[serde(rename = "background.appearance", deserialize_with = "present")]
    background_appearance: bool,
    #[serde(deserialize_with = "lenient")]
    players: Vec<Value>,
    #[serde(deserialize_with = "lenient")]
    syntax: Map<String, Value>,
    #[serde(flatten)]
    colors: Map<String, Value>,
}

fn lenient<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
    Ok(T::deserialize(d).unwrap_or_default())
}

fn present<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    IgnoredAny::deserialize(d).map(|_| true)
}

#[derive(Deserialize)]
struct Tables {
    #[serde(flatten)]
    colors: ThemeColorsRefinement,
    #[serde(flatten)]
    status: StatusColorsRefinement,
    #[serde(flatten)]
    unused: BTreeMap<String, IgnoredAny>,
}

impl Style {
    fn tables(&self, file: &Path, warnings: &mut Warnings) -> Option<Tables> {
        // Keep invalid keys for the schema to classify, without shadowing a valid spelling.
        let mut values = Map::new();
        for (key, value) in &self.colors {
            let key = key.replace('.', "_");
            if color(value).is_some() {
                values.insert(key, value.clone());
            } else {
                values.entry(key).or_insert(Value::Null);
            }
        }
        let tables = Tables::deserialize(Value::Object(values)).ok()?;
        for key in self.colors.keys() {
            if tables.unused.contains_key(&key.replace('.', "_")) {
                warnings.unused.insert((file.to_owned(), key.clone()));
            }
        }
        if self.background_appearance {
            warnings
                .unused
                .insert((file.to_owned(), "background.appearance".into()));
        }
        Some(tables)
    }
}

fn color(value: &Value) -> Option<Hsla> {
    Rgba::try_from(value.as_str()?).ok().map(Into::into)
}

pub(crate) fn prepare_colors(colors: &mut ThemeColorsRefinement, player: &PlayerColors) {
    // These surfaces have no backing color to composite against.
    for background in [
        &mut colors.background,
        &mut colors.surface_background,
        &mut colors.elevated_surface_background,
        &mut colors.panel_background,
    ]
    .into_iter()
    .flatten()
    {
        background.a = 1.;
    }
    derive_colors(colors, player);
}

/// Derive from named colors before filling in the appearance or base theme.
fn derive_colors(colors: &mut ThemeColorsRefinement, player: &PlayerColors) {
    theme::apply_theme_color_defaults(colors, player);
    colors.pane_group_border = colors.pane_group_border.or(colors.border);
    if let Some(panel) = colors.panel_background {
        colors.panel_overlay_background.get_or_insert(panel);
        if let Some(hover) = colors.element_hover {
            colors
                .panel_overlay_hover
                .get_or_insert_with(|| panel.blend(hover));
        }
    }
}

fn theme(content: &Value, file: &Path, warnings: &mut Warnings) -> Option<Theme> {
    let name = content["name"].as_str()?;
    let light = content["appearance"] == "light";
    let style = Style::deserialize(&content["style"]).ok()?;
    let mut tables = style.tables(file, warnings)?;
    theme::apply_status_color_defaults(&mut tables.status);
    let mut status = if light {
        StatusColors::light()
    } else {
        StatusColors::dark()
    };
    status.refine(&tables.status);

    let mut player = if light {
        PlayerColors::light()
    } else {
        PlayerColors::dark()
    };
    if style.players.len() > player.0.len() {
        player.0.resize(style.players.len(), PlayerColor::default());
    }
    for (base, listed) in player.0.iter_mut().zip(style.players) {
        base.cursor = color(&listed["cursor"]).unwrap_or(base.cursor);
        base.background = color(&listed["background"]).unwrap_or(base.background);
        base.selection = color(&listed["selection"]).unwrap_or(base.selection);
    }

    prepare_colors(&mut tables.colors, &player);
    let mut theme_colors = if light {
        ThemeColors::light()
    } else {
        ThemeColors::dark()
    };
    theme_colors.refine(&tables.colors);

    let mut accents = Vec::new();
    for (index, value) in style.accents.iter().enumerate() {
        if let Some(accent) = color(value) {
            accents.push(accent);
        } else {
            warnings.invalid_color(file, "accents", &index.to_string());
        }
    }

    let syntax = style.syntax.into_iter().map(|(token, highlight)| {
        (
            token,
            HighlightStyle {
                color: color(&highlight["color"]),
                background_color: color(&highlight["background_color"]),
                font_style: match highlight["font_style"].as_str() {
                    Some("italic") => Some(FontStyle::Italic),
                    Some("oblique") => Some(FontStyle::Oblique),
                    Some("normal") => Some(FontStyle::Normal),
                    _ => None,
                },
                font_weight: highlight["font_weight"]
                    .as_f64()
                    .map(|weight| FontWeight(weight as f32)),
                ..Default::default()
            },
        )
    });

    Some(Theme {
        id: format!("bundled:{name}"),
        name: name.to_owned().into(),
        appearance: if light {
            Appearance::Light
        } else {
            Appearance::Dark
        },
        styles: ThemeStyles {
            system: SystemColors::default(),
            window_background_appearance: Default::default(),
            accents: if !accents.is_empty() {
                AccentColors(accents.into())
            } else if light {
                AccentColors::light()
            } else {
                AccentColors::dark()
            },
            colors: theme_colors,
            status,
            player,
            syntax: Arc::new(SyntaxTheme::new(syntax)),
        },
    })
}

/// Builds the themes of a Zed family.
pub(crate) fn family(entries: &[Value], file: &Path, warnings: &mut Warnings) -> Vec<ThemeEntry> {
    entries
        .iter()
        .filter_map(|entry| {
            let Some(theme) = theme(entry, file, warnings) else {
                warnings.warn(file, "invalid entry in Zed theme family");
                return None;
            };
            let mut yard_colors = YardColors::new();
            overlay_yard_colors(&mut yard_colors, entry, file, warnings);
            Some(ThemeEntry::new(
                theme,
                entry["contrast"] == "high",
                yard_colors,
            ))
        })
        .collect()
}

fn parse_family(bytes: &[u8], file: &Path) -> Option<Vec<ThemeEntry>> {
    let document = serde_json::from_slice(bytes).ok()?;
    let Format::Zed(entries) = Format::classify(&document) else {
        return None;
    };
    let mut warnings = Warnings::default();
    let themes = family(entries, file, &mut warnings);
    if themes.len() != entries.len() {
        return None;
    }
    warnings.emit(log::Level::Warn);
    Some(themes)
}

/// Puts every bundled theme in the registry, replacing the fallback of the
/// same name.
pub(crate) fn load_bundled(cx: &mut App) {
    let group = tracing::info_span!(
        "theme-load",
        source = "bundled",
        count = tracing::field::Empty
    );
    let _entered = group.enter();
    let themes = parse_family(ONE, Path::new("one/one.json")).filter(|entries| {
        ["One Dark", "One Light"]
            .iter()
            .all(|name| entries.iter().any(|entry| entry.theme.name == *name))
    });
    let entries = themes.unwrap_or_else(|| {
        log::error!("could not read the bundled theme one/one.json");
        let registry = ThemeRegistry::global(cx);
        registry
            .list()
            .into_iter()
            .filter_map(|entry| registry.get(&entry.name).ok())
            .map(|theme| ThemeEntry::new(theme.as_ref().clone(), false, YardColors::new()))
            .collect()
    });
    let count = entries.len();
    Catalog::insert(cx, Source::Bundled, entries);
    group.record("count", count);
    tracing::debug!(count, "bundled themes loaded");
}

pub(crate) fn load_bundled_vscode(cx: &mut App) {
    let group = tracing::info_span!(
        "theme-load",
        source = "bundled",
        count = tracing::field::Empty
    );
    let _entered = group.enter();
    let (entries, ignored) = bundled_vscode(cx);
    let count = entries.len();
    Catalog::insert(cx, Source::Bundled, entries);
    group.record("count", count);
    tracing::debug!(count, ignored, "bundled VS Code themes loaded");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_dark_has_the_colors_of_its_file() {
        let family = parse_family(ONE, Path::new("one/one.json")).unwrap();
        let names: Vec<_> = family
            .iter()
            .map(|entry| entry.theme.name.to_string())
            .collect();
        assert_eq!(names, ["One Dark", "One Light"]);
        let dark = &family[0].theme;
        let hex = |color: Hsla| {
            let rgba = Rgba::from(color);
            format!(
                "#{:02x}{:02x}{:02x}",
                (rgba.r * 255.).round() as u8,
                (rgba.g * 255.).round() as u8,
                (rgba.b * 255.).round() as u8
            )
        };
        let colors = &dark.styles.colors;
        assert_eq!(hex(colors.editor_background), "#282c33");
        assert_eq!(hex(colors.panel_background), "#2f343e");
        assert_eq!(hex(colors.background), "#3b414d");
        assert_eq!(hex(colors.title_bar_background), "#3b414d");
        assert_eq!(hex(dark.styles.status.conflict), "#dec184");
        assert_eq!(hex(dark.styles.player.0[0].cursor), "#74ade8");
        assert!(dark.styles.syntax.style_for_name("keyword").is_some());
        assert_eq!(family[1].theme.appearance, Appearance::Light);
    }

    #[test]
    fn a_file_that_is_not_a_theme_is_refused() {
        let file = Path::new("test.json");
        assert!(parse_family(b"not json", file).is_none());
        assert!(parse_family(br#"{"themes": []}"#, file).is_none());
    }
}
