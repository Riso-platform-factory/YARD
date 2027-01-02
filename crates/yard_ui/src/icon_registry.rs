use crate::{
    IconName,
    colors::{ColorOwner, valid_slug},
};
use gpui::{App, Global, SharedString};
use std::{collections::BTreeMap, fmt};

pub(crate) const DEFAULT_PRODUCT_ICON_THEME: &str = "Default";
const MAX_SVG_BYTES: usize = 16 * 1024;

/// An icon known to YARD. Obtain one from an `IconName`, registration, or `icon_id`.
#[derive(Clone)]
pub struct IconId {
    name: SharedString,
    default: &'static [u8],
}

impl IconId {
    pub fn as_str(&self) -> &str {
        self.name.as_ref()
    }

    pub(crate) fn bytes(&self, cx: &App) -> &'static [u8] {
        replacement(cx, self).unwrap_or(self.default)
    }
}

impl PartialEq for IconId {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}
impl Eq for IconId {}

impl From<IconName> for IconId {
    fn from(icon: IconName) -> Self {
        Self {
            name: SharedString::new_static(icon.id()),
            default: icon.bytes(),
        }
    }
}

impl fmt::Debug for IconId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("IconId").field(&self.as_str()).finish()
    }
}

impl fmt::Display for IconId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Finds a built-in or registered icon with this exact id.
pub fn icon_id(cx: &App, id: &str) -> Option<IconId> {
    IconName::from_id(id)
        .map(IconId::from)
        .or_else(|| cx.try_global::<Registry>()?.icons.get(id).cloned())
}

/// The reason an icon registration was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconError {
    OutsideInit,
    InvalidName,
    Empty,
    TooLarge,
    InvalidSvg(String),
    ExternalResource,
    Duplicate,
}

impl fmt::Display for IconError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutsideInit => {
                f.write_str("registration is only allowed during the owning extension's init")
            }
            Self::InvalidName => f.write_str("invalid icon name"),
            Self::Empty => f.write_str("SVG is empty"),
            Self::TooLarge => f.write_str("SVG exceeds 16 KiB"),
            Self::InvalidSvg(error) => write!(f, "invalid SVG: {error}"),
            Self::ExternalResource => {
                f.write_str("SVG contains an image, a filter image, or an external reference")
            }
            Self::Duplicate => f.write_str("the id is already registered"),
        }
    }
}

impl std::error::Error for IconError {}

type Replacements = BTreeMap<String, &'static [u8]>;

/// A set of shapes replacing the default icons for specific ids.
pub struct ProductIconTheme {
    name: String,
    icons: Replacements,
}

impl ProductIconTheme {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            icons: BTreeMap::new(),
        }
    }

    pub fn icon(mut self, id: impl Into<String>, svg: &'static [u8]) -> Self {
        self.icons.insert(id.into(), svg);
        self
    }
}

#[derive(Default)]
struct Registry {
    icons: BTreeMap<String, IconId>,
    themes: BTreeMap<String, Replacements>,
    active: Option<String>,
    requested: Option<String>,
}
impl Global for Registry {}

fn validate_svg(cx: &App, bytes: &[u8]) -> Result<(), IconError> {
    match bytes.len() {
        0 => return Err(IconError::Empty),
        len if len > MAX_SVG_BYTES => return Err(IconError::TooLarge),
        _ => {}
    }
    let xml =
        std::str::from_utf8(bytes).map_err(|error| IconError::InvalidSvg(error.to_string()))?;
    let document = roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            // Like GPUI, allow internal entities. The default resolver cannot load external ones.
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(|error| IconError::InvalidSvg(error.to_string()))?;
    if document
        .descendants()
        .filter(|node| node.is_element())
        .any(|node| {
            matches!(node.tag_name().name(), "image" | "feImage")
                || node.attributes().any(|attribute| {
                    attribute.name() == "href" && !attribute.value().starts_with('#')
                })
        })
    {
        return Err(IconError::ExternalResource);
    }
    cx.svg_renderer()
        .parse_svg(bytes)
        .map(|_| ())
        .map_err(|error| IconError::InvalidSvg(error.to_string()))
}

/// Registers a validated SVG icon owned by `extension` during its initialization.
pub fn register_owned_icon(
    cx: &mut App,
    extension: &str,
    owner: Option<&ColorOwner>,
    name: &str,
    svg: &'static [u8],
) -> Result<IconId, IconError> {
    let _group = tracing::info_span!("icon-register", extension, name).entered();
    let id = format!("{extension}.{name}");
    let result = (|| {
        if !owner.is_some_and(|owner| owner.can_register_icons(cx, extension)) {
            return Err(IconError::OutsideInit);
        }
        if !valid_slug(name) {
            return Err(IconError::InvalidName);
        }
        validate_svg(cx, svg)?;
        let icons = &mut cx.default_global::<Registry>().icons;
        match icons.entry(id.clone()) {
            std::collections::btree_map::Entry::Occupied(_) => Err(IconError::Duplicate),
            std::collections::btree_map::Entry::Vacant(entry) => Ok(entry
                .insert(IconId {
                    name: id.clone().into(),
                    default: svg,
                })
                .clone()),
        }
    })();
    match &result {
        Ok(_) => tracing::debug!(id, "registered icon"),
        Err(error) => log::warn!("icon {id}: {error}"),
    }
    result
}

/// Registers a product icon theme owned by `extension` during its initialization.
pub fn register_owned_product_icon_theme(
    cx: &mut App,
    extension: &str,
    owner: Option<&ColorOwner>,
    mut theme: ProductIconTheme,
) {
    let name = theme.name;
    let _group = tracing::info_span!(
        "product-icon-theme-register", extension, theme = %name, count = theme.icons.len(),
    )
    .entered();
    if !owner.is_some_and(|owner| owner.can_register_icons(cx, extension)) {
        log::warn!("product icon theme {name:?}: {}", IconError::OutsideInit);
        return;
    }
    if name == DEFAULT_PRODUCT_ICON_THEME
        || cx.default_global::<Registry>().themes.contains_key(&name)
    {
        log::warn!("product icon theme {name:?} is already reserved or registered");
        return;
    }
    theme
        .icons
        .retain(|id, bytes| match validate_svg(cx, bytes) {
            Ok(()) => {
                tracing::debug!(id, "validated icon");
                true
            }
            Err(error) => {
                log::warn!("product icon theme icon {id}: {error}");
                tracing::debug!(id, "dropped invalid icon");
                false
            }
        });
    cx.global_mut::<Registry>().themes.insert(name, theme.icons);
}

pub(crate) fn finish_product_icon_registration(cx: &mut App) {
    let _group = tracing::info_span!("product-icon-themes-finish").entered();
    let mut themes = std::mem::take(&mut cx.default_global::<Registry>().themes);
    for (theme, icons) in &mut themes {
        icons.retain(|id, _| {
            if icon_id(cx, id).is_some() {
                true
            } else {
                log::warn!("product icon theme {theme:?}: unknown icon id {id}");
                false
            }
        });
        tracing::debug!(theme, kept = icons.len(), "finished product icon theme");
    }
    cx.global_mut::<Registry>().themes = themes;
}

pub(crate) fn product_icon_theme_names(cx: &App) -> Vec<String> {
    let mut names = vec![DEFAULT_PRODUCT_ICON_THEME.into()];
    if let Some(registry) = cx.try_global::<Registry>() {
        names.extend(registry.themes.keys().cloned());
    }
    names
}

pub(crate) fn apply_product_icon_theme(cx: &mut App, name: &str) {
    let requested = (name != DEFAULT_PRODUCT_ICON_THEME).then_some(name);
    let current = cx.try_global::<Registry>();
    let active = current
        .filter(|registry| registry.themes.contains_key(name))
        .map(|_| name);
    if current.and_then(|registry| registry.requested.as_deref()) == requested
        && current.and_then(|registry| registry.active.as_deref()) == active
    {
        return;
    }

    let _group = tracing::info_span!("product-icon-theme-apply", theme = name).entered();
    let registry = cx.default_global::<Registry>();
    registry.requested = requested.map(str::to_owned);
    let count = match registry.themes.get(name) {
        Some(icons) => icons.len(),
        None => {
            if name != DEFAULT_PRODUCT_ICON_THEME {
                log::warn!("product icon theme {name:?} is not registered");
            }
            0
        }
    };
    tracing::debug!(count, "applied product icon theme");
    if registry.active.as_deref() != active {
        registry.active = active.map(str::to_owned);
        cx.refresh_windows();
    }
}

pub(crate) fn replacement(cx: &App, id: &IconId) -> Option<&'static [u8]> {
    let registry = cx.try_global::<Registry>()?;
    registry
        .themes
        .get(registry.active.as_ref()?)?
        .get(id.as_str())
        .copied()
}
