mod builtin;
mod controls;
mod customizations;

use self::{builtin::BUILTIN_COLORS, customizations::Customizations};
use gpui::{App, Global, Hsla, Rgba};
use serde_json::Value;
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap, HashSet, btree_map::Entry},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use theme::{Appearance, GlobalTheme};

pub(crate) use builtin::canonical_name;
pub(crate) use controls::{ToggleRole, ToggleState, indicator_box, toggle_colors};
pub(crate) use customizations::parse_hex;

use crate::forced_colors::SystemPalette;
use crate::theme_catalog::ThemeEntry;
use crate::theme_setting::{AppliedTheme, ColorInputs};

pub(crate) struct ThemeOverlay {
    pub read: fn(&App) -> Option<SystemPalette>,
    pub resolve: fn(&str, SystemPalette) -> Option<Hsla>,
    pub apply: fn(&mut theme::Theme, SystemPalette),
}
impl Global for ThemeOverlay {}

pub(crate) fn install_overlay(cx: &mut App, overlay: ThemeOverlay) {
    cx.set_global(overlay);
}

/// Whether the current theme is drawing with the system contrast palette.
pub fn forced_colors_active(cx: &App) -> bool {
    crate::forced_colors::active_palette(cx).is_some()
}

/// A literal color or a reference to another color id.
#[derive(Clone, Copy)]
pub enum Color {
    Literal(Hsla),
    Token(&'static str),
}

impl From<Hsla> for Color {
    fn from(color: Hsla) -> Self {
        Self::Literal(color)
    }
}

impl From<Rgba> for Color {
    fn from(color: Rgba) -> Self {
        Self::Literal(color.into())
    }
}

/// The defaults and description of a color owned by an extension.
#[derive(Clone)]
pub struct ColorDefinition {
    name: &'static str,
    description: &'static str,
    light: Option<Color>,
    dark: Option<Color>,
    high_contrast_light: Option<Color>,
    high_contrast_dark: Option<Color>,
}

impl ColorDefinition {
    pub fn new(name: &'static str, description: &'static str) -> Self {
        Self {
            name,
            description,
            light: None,
            dark: None,
            high_contrast_light: None,
            high_contrast_dark: None,
        }
    }

    pub fn light(mut self, color: impl Into<Color>) -> Self {
        self.light = Some(color.into());
        self
    }

    pub fn dark(mut self, color: impl Into<Color>) -> Self {
        self.dark = Some(color.into());
        self
    }

    pub fn high_contrast_light(mut self, color: impl Into<Color>) -> Self {
        self.high_contrast_light = Some(color.into());
        self
    }

    pub fn high_contrast_dark(mut self, color: impl Into<Color>) -> Self {
        self.high_contrast_dark = Some(color.into());
        self
    }

    fn default_for(&self, appearance: Appearance, high_contrast: bool) -> Option<Color> {
        let (normal, contrast) = match appearance {
            Appearance::Light => (self.light, self.high_contrast_light),
            Appearance::Dark => (self.dark, self.high_contrast_dark),
        };
        if high_contrast {
            contrast.or(normal)
        } else {
            normal
        }
    }
}

#[derive(Default)]
struct Registry {
    owners: HashSet<Arc<str>>,
    claims_closed: bool,
    definitions: BTreeMap<String, Option<ColorDefinition>>,
    revision: usize,
    registration_finished: bool,
    high_contrast: bool,
    raw_overrides: Option<Value>,
    overrides: Customizations,
    warned_aliases: HashSet<String>,
    warned_unknown: HashSet<String>,
    snapshot: Option<Snapshot>,
    last_miss: Cell<Option<Instant>>,
}

impl Global for Registry {}

impl Registry {
    fn contrast_for(&self, base: &ThemeEntry, requested: bool) -> bool {
        self.high_contrast || requested || base.high_contrast
    }
}

struct Snapshot {
    revision: Option<usize>,
    high_contrast: bool,
    colors: HashMap<String, Hsla>,
}

pub(crate) fn valid_slug(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
        && bytes.all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
        })
}

/// An opaque key authorizing registration in one app's color namespace.
pub struct ColorOwner(Arc<str>, Mutex<IconInit>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum IconInit {
    Pending,
    Running,
    Suspended,
    Finished,
}

impl ColorOwner {
    fn owns(&self, cx: &App, namespace: &str) -> bool {
        cx.try_global::<Registry>()
            .and_then(|registry| registry.owners.get(namespace))
            .is_some_and(|key| Arc::ptr_eq(key, &self.0))
    }

    /// Runs the extension's startup callback with icon registration open for its owner.
    pub fn with_icon_init(&self, cx: &mut App, init: impl FnOnce(&mut App)) {
        let restore = if self.owns(cx, &self.0) {
            let mut state = self.1.lock().unwrap();
            match *state {
                IconInit::Pending => {
                    *state = IconInit::Running;
                    Some(IconInit::Finished)
                }
                IconInit::Running => {
                    *state = IconInit::Suspended;
                    Some(IconInit::Running)
                }
                IconInit::Suspended | IconInit::Finished => None,
            }
        } else {
            None
        };
        struct Restore<'a>(&'a Mutex<IconInit>, IconInit);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                *self.0.lock().unwrap() = self.1;
            }
        }
        let _restore = restore.map(|state| Restore(&self.1, state));
        if restore != Some(IconInit::Finished) {
            log::warn!("icon registration cannot reopen for extension {:?}", self.0);
        }
        init(cx);
    }

    pub(crate) fn can_register_icons(&self, cx: &App, namespace: &str) -> bool {
        *self.1.lock().unwrap() == IconInit::Running && self.owns(cx, namespace)
    }
}

/// Whether the shell can claim a namespace or the name is already reserved.
pub enum ColorNamespaceStatus {
    Available,
    Claimed,
    Closed,
}

/// Reports whether `namespace` is available to claim, already claimed, or closed.
pub fn color_namespace_status(cx: &App, namespace: &str) -> ColorNamespaceStatus {
    if let Some(registry) = cx.try_global::<Registry>() {
        if registry.owners.contains(namespace) {
            return ColorNamespaceStatus::Claimed;
        }
        if registry.claims_closed {
            return ColorNamespaceStatus::Closed;
        }
    }
    ColorNamespaceStatus::Available
}

/// Closes color namespace claims for this application before extension initialization.
pub fn close_color_namespace_claims(cx: &mut App) {
    cx.default_global::<Registry>().claims_closed = true;
}

/// Claims a color namespace once for this application during startup.
pub fn claim_color_namespace(cx: &mut App, namespace: &str) -> Option<ColorOwner> {
    let registry = cx.default_global::<Registry>();
    if registry.claims_closed {
        log::warn!("cannot claim color namespace {namespace:?} after claims have closed");
        return None;
    }
    if namespace == "yard" || !valid_slug(namespace) {
        return None;
    }
    let owners = &mut registry.owners;
    if owners.contains(namespace) {
        return None;
    }
    let namespace = Arc::<str>::from(namespace);
    owners.insert(namespace.clone());
    Some(ColorOwner(namespace, Mutex::new(IconInit::Pending)))
}

/// Registers colors in the namespace authorized by the owner key.
pub fn register_colors(cx: &mut App, owner: &ColorOwner, definitions: &[ColorDefinition]) {
    let extension = owner.0.as_ref();
    let _group =
        tracing::info_span!("color-register", extension, count = definitions.len()).entered();
    let accepted = register_definitions(cx, owner, definitions);
    tracing::debug!(
        accepted,
        refused = definitions.len() - accepted,
        "registered colors"
    );
}

fn register_definitions(
    cx: &mut App,
    owner: &ColorOwner,
    definitions: &[ColorDefinition],
) -> usize {
    let extension = owner.0.as_ref();
    let registry = cx.default_global::<Registry>();
    if !registry
        .owners
        .get(extension)
        .is_some_and(|key| Arc::ptr_eq(key, &owner.0))
    {
        log::warn!("color namespace {extension:?} is not owned by this key");
        return 0;
    }
    let schedule_refresh = registry.registration_finished
        && registry
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.revision)
            == Some(registry.revision);
    let previous_revision = registry.revision;
    let mut accepted = 0;
    for definition in definitions {
        if !valid_slug(definition.name) {
            log::warn!(
                "invalid color name {:?} for extension {extension:?}",
                definition.name
            );
            continue;
        }
        let id = format!("{extension}.{}", definition.name);
        match registry.definitions.entry(id) {
            Entry::Occupied(mut entry) => {
                log::warn!("duplicate color id {:?}", entry.key());
                if entry.insert(None).is_some() {
                    registry.revision += 1;
                }
            }
            Entry::Vacant(entry) => {
                registry.revision += 1;
                if definition.light.is_some() && definition.dark.is_some() {
                    entry.insert(Some(definition.clone()));
                    accepted += 1;
                } else {
                    log::warn!("color {:?} needs light and dark defaults", entry.key());
                    entry.insert(None);
                }
            }
        }
    }
    if schedule_refresh && previous_revision != registry.revision {
        cx.defer(refresh);
    }
    accepted
}

/// Returns an accent color from the active theme by index, wrapping past the end.
///
/// Accent colors are for telling items apart (such as series or levels),
/// never for conveying meaning.
pub fn accent_color(index: usize, cx: &App) -> Hsla {
    let accents = &GlobalTheme::theme(cx).styles.accents.0;
    accents[index % accents.len()]
}

/// Looks up a built-in or registered color in the active snapshot.
pub fn color(id: &str, cx: &App) -> Option<Hsla> {
    let registry = cx.try_global::<Registry>()?;
    let id = canonical_name(id);
    let color = registry.snapshot.as_ref()?.colors.get(id).copied();
    if color.is_none() && tracing::enabled!(tracing::Level::TRACE) {
        let now = Instant::now();
        if registry
            .last_miss
            .get()
            .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(1))
        {
            registry.last_miss.set(Some(now));
            tracing::trace!(id, "color-resolve miss");
        }
    }
    color
}

pub(crate) fn contrast_for(cx: &App, base: &ThemeEntry, requested: bool) -> bool {
    cx.global::<Registry>().contrast_for(base, requested)
}

/// Returns whether the active color snapshot uses high-contrast defaults.
pub fn high_contrast(cx: &App) -> bool {
    cx.try_global::<Registry>()
        .and_then(|registry| registry.snapshot.as_ref())
        .is_some_and(|snapshot| snapshot.high_contrast)
}

/// Changes the application-wide contrast used to select registered color defaults.
pub fn set_high_contrast(cx: &mut App, high_contrast: bool) {
    let registry = cx.default_global::<Registry>();
    if registry.high_contrast != high_contrast {
        registry.high_contrast = high_contrast;
        refresh(cx);
    }
}

/// Registers the platform colors used by the window bars.
pub fn register_window_bar_colors(cx: &mut App) {
    let registry = cx.default_global::<Registry>();
    if !registry.owners.contains("yard") {
        let namespace: Arc<str> = "yard".into();
        registry.owners.insert(namespace.clone());
        let owner = ColorOwner(namespace, Mutex::new(IconInit::Pending));
        let definitions = [
            (
                "activity-bar-background",
                "Activity Bar background",
                "title_bar_background",
            ),
            ("activity-bar-border", "Activity Bar border", "border"),
            (
                "side-bar-background",
                "Side Bar background",
                "panel_background",
            ),
            ("side-bar-border", "Side Bar border", "border"),
        ]
        .map(|(name, description, token)| {
            let color = Color::Token(token);
            ColorDefinition::new(name, description)
                .light(color)
                .dark(color)
        });
        register_colors(cx, &owner, &definitions);
    }
}

pub(crate) fn init(cx: &mut App) {
    let input = cx.global::<AppliedTheme>().colors.clone();
    rebuild(cx, &input, false, false);
}

pub(crate) fn apply(
    cx: &mut App,
    input: &ColorInputs,
    raw_overrides: Value,
    preview: bool,
) -> bool {
    let registry = cx.global_mut::<Registry>();
    let mut changed = false;
    if registry.raw_overrides.as_ref() != Some(&raw_overrides) {
        let overrides = Customizations::parse(&raw_overrides, &mut registry.warned_aliases);
        changed = registry.overrides != overrides;
        registry.overrides = overrides;
        registry.raw_overrides = Some(raw_overrides);
    }
    rebuild(cx, input, changed, preview)
}

pub(crate) fn finish_registration(cx: &mut App) {
    let registry = cx.default_global::<Registry>();
    if !registry.registration_finished {
        registry.registration_finished = true;
        refresh(cx);
    }
}

fn refresh(cx: &mut App) {
    if let Some(input) = cx
        .try_global::<AppliedTheme>()
        .map(|applied| applied.colors.clone())
        && rebuild(cx, &input, false, false)
    {
        cx.refresh_windows();
    }
}

pub(crate) fn forced_palette(cx: &App) -> Option<SystemPalette> {
    cx.try_global::<ThemeOverlay>()
        .and_then(|hook| (hook.read)(cx))
}

fn rebuild(cx: &mut App, input: &ColorInputs, overrides_changed: bool, preview: bool) -> bool {
    let previous = &cx.global::<AppliedTheme>().colors;
    let base = &input.base;
    let base_changed = !Arc::ptr_eq(&previous.base, base);
    let forced_palette = input.forced_palette;
    let palette_changed = previous.forced_palette != forced_palette;
    let forced = cx
        .try_global::<ThemeOverlay>()
        .and_then(|hook| forced_palette.map(|palette| (palette, hook.resolve, hook.apply)));
    let registry = cx.default_global::<Registry>();
    let base_changed = base_changed || registry.snapshot.is_none();
    let revision = registry.registration_finished.then_some(registry.revision);
    let high_contrast = registry.contrast_for(base, input.requested);
    if !base_changed
        && !overrides_changed
        && !palette_changed
        && registry.snapshot.as_ref().is_some_and(|previous| {
            previous.revision == revision && previous.high_contrast == high_contrast
        })
    {
        return false;
    }

    let _group = if preview {
        tracing::trace_span!(
            "color-snapshot",
            theme = %base.theme.name,
            forced_colors = forced_palette.is_some()
        )
    } else {
        tracing::info_span!(
            "color-snapshot",
            theme = %base.theme.name,
            forced_colors = forced_palette.is_some()
        )
    }
    .entered();
    let scoped = registry.overrides.scoped.get(base.theme.name.as_ref());
    let overrides = |id: &str| {
        scoped
            .and_then(|scope| scope.get(id))
            .or_else(|| registry.overrides.global.get(id))
            .copied()
    };

    let mut modified = None;
    let mut overridden_builtins = 0;
    for builtin in BUILTIN_COLORS {
        if let Some(value) = forced
            .and_then(|(palette, resolve, _)| resolve(builtin.name, palette))
            .or_else(|| overrides(builtin.name))
        {
            let theme = modified.get_or_insert_with(|| base.theme.as_ref().clone());
            (builtin.set)(&mut theme.styles, value);
            overridden_builtins += 1;
        }
    }
    if let Some((palette, _, apply)) = forced {
        let theme = modified.get_or_insert_with(|| base.theme.as_ref().clone());
        apply(theme, palette);
    }
    let theme = modified.map_or_else(|| base.theme.clone(), Arc::new);
    let mut colors = HashMap::with_capacity(BUILTIN_COLORS.len() + registry.definitions.len());
    colors.extend(
        BUILTIN_COLORS
            .iter()
            .map(|builtin| (builtin.name.to_owned(), (builtin.get)(&theme.styles))),
    );
    let builtin_count = colors.len();
    if registry.registration_finished {
        let unknown = registry
            .overrides
            .keys()
            .filter(|id| !registry.definitions.contains_key(*id) && !colors.contains_key(*id));
        for id in unknown {
            if !registry.warned_unknown.contains(id) {
                registry.warned_unknown.insert(id.to_owned());
                log::warn!("unknown color customization key {id:?}");
            } else {
                tracing::debug!(id, "unknown color customization key");
            }
        }
        resolve_registered(&mut colors, registry, base, high_contrast, overrides);
        if let Some((palette, resolve, _)) = forced {
            // Aliases of a system role inherit its precedence over customizations.
            // Literal extension colors and aliases without a system role stay resolved above.
            for (id, definition) in &registry.definitions {
                let mut current = definition.as_ref();
                for _ in 0..registry.definitions.len() {
                    let Some(Color::Token(target)) = current.and_then(|definition| {
                        definition.default_for(base.theme.appearance(), high_contrast)
                    }) else {
                        break;
                    };
                    if let Some(value) = resolve(target, palette) {
                        colors.insert(id.clone(), value);
                        break;
                    }
                    current = registry.definitions.get(target).and_then(Option::as_ref);
                }
            }
        }
    }

    if preview {
        tracing::trace!(
            builtins = builtin_count,
            overridden_builtins,
            registered = colors.len() - builtin_count,
            "rebuilt colors"
        );
    } else {
        tracing::debug!(
            builtins = builtin_count,
            overridden_builtins,
            registered = colors.len() - builtin_count,
            "rebuilt colors"
        );
    }
    registry.snapshot = Some(Snapshot {
        revision,
        high_contrast,
        colors,
    });

    if base_changed || theme.styles != GlobalTheme::theme(cx).styles {
        GlobalTheme::update_theme(cx, theme);
    }
    true
}

fn resolve_registered(
    colors: &mut HashMap<String, Hsla>,
    registry: &Registry,
    base: &ThemeEntry,
    high_contrast: bool,
    overrides: impl Fn(&str) -> Option<Hsla>,
) {
    let mut resolved = HashMap::new();
    let mut path = Vec::new();
    let roots = registry
        .definitions
        .iter()
        .filter_map(|(id, definition)| definition.as_ref().map(|_| id.as_str()));
    for root in roots {
        let mut id = root;
        let value = loop {
            if let Some(color) = colors.get(id) {
                break Some(*color);
            }
            if let Some(color) = resolved.get(id) {
                if path.contains(&id) {
                    log::warn!("color reference cycle at {id:?}");
                }
                break *color;
            }
            // The provisional entry lets a back edge terminate without recursion.
            resolved.insert(id, None);
            let Some(definition) = registry.definitions.get(id).and_then(Option::as_ref) else {
                log::warn!("unresolved color reference to {id:?}");
                break None;
            };
            path.push(id);
            if let Some(color) = overrides(id).or_else(|| base.yard_colors.get(id).copied()) {
                break Some(color);
            }
            match definition.default_for(base.theme.appearance(), high_contrast) {
                Some(Color::Literal(color)) => break Some(color),
                Some(Color::Token(target)) => id = canonical_name(target),
                None => break None,
            }
        };
        for id in path.drain(..) {
            resolved.insert(id, value);
        }
    }
    colors.extend(
        resolved
            .into_iter()
            .filter_map(|(id, value)| value.map(|color| (id.to_owned(), color))),
    );
}

pub(crate) fn customizations_schema(cx: &App) -> Value {
    let registered = cx
        .try_global::<Registry>()
        .into_iter()
        .flat_map(|registry| &registry.definitions)
        .filter_map(|(id, definition)| {
            Some((id.as_str(), definition.as_ref()?.description.to_owned()))
        });
    let builtins = BUILTIN_COLORS
        .iter()
        .map(|builtin| (builtin.name, builtin.name.replace('_', " ")));
    customizations::schema(builtins.chain(registered))
}
