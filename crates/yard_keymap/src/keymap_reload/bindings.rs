//! Every binding kept as written, so that it can be built again for another
//! keyboard layout.

use gpui::{
    Action, App, Global, KeyBinding, KeyBindingContextPredicate, KeybindingKeystroke, Keystroke,
};
use std::{collections::HashSet, rc::Rc};

/// Who registered a binding. Bindings are built in this order, so a later
/// source wins over an earlier one on the same keys at the same context depth.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindingSource {
    /// The shell's default bindings.
    Shell,
    /// The UI kit's default bindings.
    Ui,
    /// An extension's bindings, by the extension's name.
    Extension(String),
    /// The user keymap.
    User,
}

impl BindingSource {
    fn rank(&self) -> u8 {
        match self {
            Self::Shell => 0,
            Self::Ui => 1,
            Self::Extension(_) => 2,
            Self::User => 3,
        }
    }
}

/// Maps one keystroke for a layout, given whether the binding uses key
/// equivalents. It stands in for the platform's keyboard mapper.
pub type KeystrokeMapper<'a> = &'a dyn Fn(Keystroke, bool) -> KeybindingKeystroke;

/// A binding as written: its keystrokes text, its action, its context, and
/// whether it is built with the current layout's key equivalents.
pub struct BindingSpec {
    pub keystrokes: String,
    pub action: Box<dyn Action>,
    pub action_name: &'static str,
    pub context: Option<String>,
    pub use_key_equivalents: bool,
    pub source: BindingSource,
}

impl BindingSpec {
    /// A default binding, written for the US layout. It is built with the
    /// current layout's key equivalents on every system, as Zed's default
    /// keymaps are.
    pub fn new(
        keystrokes: impl Into<String>,
        action: Box<dyn Action>,
        context: Option<&str>,
        source: BindingSource,
    ) -> Self {
        Self {
            keystrokes: keystrokes.into(),
            action_name: action.name(),
            action,
            context: context.map(str::to_owned),
            use_key_equivalents: true,
            source,
        }
    }

    /// Whether `other` is the same binding from the same source.
    fn same_as(&self, other: &Self) -> bool {
        self.source == other.source
            && self.keystrokes == other.keystrokes
            && self.action_name == other.action_name
            && self.action.partial_eq(other.action.as_ref())
            && self.context == other.context
            && self.use_key_equivalents == other.use_key_equivalents
    }

    /// Builds the binding with the current keyboard mapper, or with `mapper`
    /// when one is given. A binding that cannot be built is skipped with an
    /// `INFO` naming it.
    fn build(&self, cx: &App, mapper: Option<KeystrokeMapper>) -> Option<KeyBinding> {
        self.try_build(cx, mapper)
            .inspect_err(|reason| {
                tracing::info!(
                    keys = self.keystrokes.as_str(),
                    action = self.action_name,
                    context = self.context.as_deref().unwrap_or(""),
                    reason = reason.as_str(),
                    "binding refused"
                );
            })
            .ok()
    }

    /// Inspect a binding without logging a refusal again when listing shortcuts.
    pub(crate) fn try_build(
        &self,
        cx: &App,
        mapper: Option<KeystrokeMapper>,
    ) -> Result<KeyBinding, String> {
        if self.keystrokes.split_whitespace().next().is_none() {
            return Err("empty key sequence".into());
        }
        let context = self
            .context
            .as_deref()
            .map(KeyBindingContextPredicate::parse)
            .transpose()
            .map_err(|error| error.to_string())?
            .map(Rc::new);
        let loaded = match mapper {
            None => KeyBinding::load(
                &self.keystrokes,
                self.action.boxed_clone(),
                context,
                self.use_key_equivalents,
                None,
                cx,
            ),
            // GPUI builds through a mapper only inside `KeyBinding::load`,
            // with the application's own. A given mapper maps each keystroke
            // here, and the mapped keystrokes are loaded as written.
            Some(mapper) => {
                let os = cx.platform_info().os;
                let mut mapped = Vec::new();
                for source in self.keystrokes.split_whitespace() {
                    let keystroke =
                        Keystroke::parse_with_os(source, os).map_err(|error| error.to_string())?;
                    mapped.push(mapper(keystroke, self.use_key_equivalents).unparse(os));
                }
                KeyBinding::load(
                    &mapped.join(" "),
                    self.action.boxed_clone(),
                    context,
                    false,
                    None,
                    cx,
                )
            }
        }
        .map_err(|error| error.to_string())?;
        if loaded.keystrokes().iter().any(|key| key.key().is_empty()) {
            return Err("missing key after `-`".into());
        }
        Ok(loaded)
    }
}

impl Clone for BindingSpec {
    fn clone(&self) -> Self {
        Self {
            keystrokes: self.keystrokes.clone(),
            action: self.action.boxed_clone(),
            action_name: self.action_name,
            context: self.context.clone(),
            use_key_equivalents: self.use_key_equivalents,
            source: self.source.clone(),
        }
    }
}

impl std::fmt::Debug for BindingSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BindingSpec")
            .field("keystrokes", &self.keystrokes)
            .field("action_name", &self.action_name)
            .field("context", &self.context)
            .field("use_key_equivalents", &self.use_key_equivalents)
            .field("source", &self.source)
            .finish()
    }
}

/// What tells a live binding apart: its keystrokes, its context, and its
/// action, compared with its input.
pub(crate) struct BindingId {
    keystrokes: Vec<KeybindingKeystroke>,
    context: Option<String>,
    action: Box<dyn Action>,
}

impl PartialEq for BindingId {
    fn eq(&self, other: &Self) -> bool {
        self.keystrokes == other.keystrokes
            && self.context == other.context
            && self.action.partial_eq(other.action.as_ref())
    }
}

fn id_of(binding: &KeyBinding) -> BindingId {
    BindingId {
        keystrokes: binding.keystrokes().to_vec(),
        context: binding.predicate().map(|context| context.to_string()),
        action: binding.action().boxed_clone(),
    }
}

fn live_ids(cx: &App) -> Vec<BindingId> {
    cx.key_bindings().borrow().bindings().map(id_of).collect()
}

/// The kept bindings, in the order they are built, and the live bindings
/// built from them, so that a rebuild can tell which live bindings were
/// installed directly through GPUI.
#[derive(Default)]
struct Specs {
    kept: Vec<BindingSpec>,
    built: Vec<BindingId>,
    warned_aliases: HashSet<&'static str>,
}

impl Global for Specs {}

pub(crate) fn first_alias_use(cx: &mut App, alias: &'static str) -> bool {
    cx.default_global::<Specs>().warned_aliases.insert(alias)
}

/// What runs after the bindings changed.
struct AfterRebuild(Rc<dyn Fn(&mut App)>);

impl Global for AfterRebuild {}

/// The live bindings when the menus were last installed.
struct MenuBaseline(Vec<BindingId>);

impl Global for MenuBaseline {}

/// Sets what runs after the bindings changed: after a rebuild that changed
/// them, by a layout change or a `keymap.json` reload, and after a
/// registration appended bindings. For example, it sets the native menus
/// again so that their key labels match; it then calls [`menus_installed`].
pub fn on_bindings_rebuilt(cx: &mut App, after_rebuild: impl Fn(&mut App) + 'static) {
    cx.set_global(AfterRebuild(Rc::new(after_rebuild)));
}

/// Records the live bindings as the ones the menus were just installed
/// with. Every menu install calls it, so that a rebuild sets the menus again
/// only when the bindings differ from them.
pub fn menus_installed(cx: &mut App) {
    let installed = live_ids(cx);
    tracing::trace!(count = installed.len(), "menu bindings recorded");
    cx.set_global(MenuBaseline(installed));
}

/// Builds `specs` (all of them, or those `filter` accepts) and binds the ones
/// that build. Returns, for each spec, whether it was bound.
fn bind_specs(
    cx: &mut App,
    specs: &[BindingSpec],
    mapper: Option<KeystrokeMapper>,
    filter: impl Fn(&BindingSpec) -> bool,
) -> Vec<bool> {
    let built: Vec<_> = specs
        .iter()
        .map(|spec| filter(spec).then(|| spec.build(cx, mapper)).flatten())
        .collect();
    let bound = built.iter().map(Option::is_some).collect();
    let built: Vec<_> = built.into_iter().flatten().collect();
    cx.default_global::<Specs>()
        .built
        .extend(built.iter().map(id_of));
    cx.bind_keys(built);
    bound
}

/// Builds and binds the user keymap's `specs` after the live bindings.
/// Returns, for each one, whether it was bound.
pub(crate) fn bind_user_specs(cx: &mut App, specs: &[BindingSpec]) -> Vec<bool> {
    bind_specs(cx, specs, None, |_| true)
}

/// Keeps `specs` and binds them. Returns, for each one, whether this call
/// bound it. A spec already kept is not kept or bound again.
///
/// A batch is ordered by source first. It is appended to the live bindings
/// while that keeps the build order; otherwise every binding is built again,
/// so that, for example, an extension that binds after the user keymap does
/// not win over it.
pub fn register_bindings(cx: &mut App, specs: Vec<BindingSpec>) -> Vec<bool> {
    let mut bound = vec![false; specs.len()];
    let kept = &cx.default_global::<Specs>().kept;
    let mut new: Vec<(usize, BindingSpec)> = Vec::with_capacity(specs.len());
    for (index, spec) in specs.into_iter().enumerate() {
        if kept
            .iter()
            .chain(new.iter().map(|(_, spec)| spec))
            .any(|other| other.same_as(&spec))
        {
            tracing::trace!(
                keys = spec.keystrokes.as_str(),
                action = spec.action_name,
                "already kept"
            );
            continue;
        }
        new.push((index, spec));
    }
    let Some(first) = new.iter().map(|(_, spec)| spec.source.rank()).min() else {
        return bound;
    };
    new.sort_by_key(|(_, spec)| spec.source.rank());
    let in_order = kept.iter().all(|spec| spec.source.rank() <= first);
    // Appending after a binding installed directly through GPUI would put the
    // batch after it; a rebuild keeps it after the extensions instead.
    if in_order && foreign_bindings(cx).is_empty() {
        let (indices, specs): (Vec<_>, Vec<_>) = new.into_iter().unzip();
        cx.default_global::<Specs>()
            .kept
            .extend(specs.iter().cloned());
        let appended = bind_specs(cx, &specs, None, |_| true);
        let any = appended.contains(&true);
        for (index, was_bound) in indices.into_iter().zip(appended) {
            bound[index] = was_bound;
        }
        // The live bindings changed without a rebuild; the menus follow them.
        // During startup nothing is set yet, and the startup sets the menus.
        if any {
            after_rebuild(cx);
        }
        return bound;
    }
    let kept = &mut cx.default_global::<Specs>().kept;
    let mut positions: Vec<(usize, usize)> = Vec::with_capacity(new.len());
    for (index, spec) in new {
        let rank = spec.source.rank();
        let position = kept
            .iter()
            .position(|kept| kept.source.rank() > rank)
            .unwrap_or(kept.len());
        kept.insert(position, spec);
        for (_, earlier) in &mut positions {
            if *earlier >= position {
                *earlier += 1;
            }
        }
        positions.push((index, position));
    }
    let rebuilt = rebuild(cx, None);
    for (index, position) in positions {
        bound[index] = rebuilt[position];
    }
    bound
}

/// Replaces the kept user keymap bindings without binding them.
pub(crate) fn keep_user_bindings(cx: &mut App, user: Vec<BindingSpec>) {
    let kept = &mut cx.default_global::<Specs>().kept;
    kept.retain(|spec| spec.source != BindingSource::User);
    kept.extend(user);
}

/// The live bindings that were installed directly through GPUI rather than
/// built from the kept bindings, in their order.
fn foreign_bindings(cx: &App) -> Vec<KeyBinding> {
    let Some(specs) = cx.try_global::<Specs>() else {
        return cx.key_bindings().borrow().bindings().cloned().collect();
    };
    let mut built: Vec<&BindingId> = specs.built.iter().collect();
    cx.key_bindings()
        .borrow()
        .bindings()
        .filter(|binding| {
            let id = id_of(binding);
            match built.iter().position(|built| **built == id) {
                Some(index) => {
                    built.swap_remove(index);
                    false
                }
                None => true,
            }
        })
        .cloned()
        .collect()
}

/// The live bindings before a rebuild cleared them: the ones installed
/// directly through GPUI, to bind them again, and all of them, to tell
/// whether the rebuild changed anything when no menus follow the bindings.
pub(crate) struct Cleared {
    pub(crate) foreign: Vec<KeyBinding>,
    pub(crate) before: Vec<BindingId>,
}

/// Clears the live bindings, keeping the ones installed directly through
/// GPUI to bind them again.
pub(crate) fn clear_keeping_foreign(cx: &mut App) -> Cleared {
    let cleared = Cleared {
        foreign: foreign_bindings(cx),
        before: live_ids(cx),
    };
    cx.default_global::<Specs>().built.clear();
    cx.clear_key_bindings();
    cleared
}

/// Logs the rebuild, and runs what was set with [`on_bindings_rebuilt`] only
/// when the bindings changed. With something set, they changed when they
/// differ from the ones the menus were last installed with; without, when
/// they differ from the ones `before` the rebuild.
pub(crate) fn finish_rebuild(cx: &mut App, before: Vec<BindingId>, foreign: usize) {
    let after = live_ids(cx);
    let changed = if cx.has_global::<AfterRebuild>() {
        cx.try_global::<MenuBaseline>()
            .is_none_or(|baseline| baseline.0 != after)
    } else {
        before != after
    };
    tracing::debug!(count = after.len(), foreign, changed, "bindings rebuilt");
    if changed {
        after_rebuild(cx);
    }
}

/// Binds every kept binding but the user keymap's, in order. Returns how
/// many were bound.
pub(crate) fn bind_defaults(cx: &mut App, mapper: Option<KeystrokeMapper>) -> usize {
    let kept = std::mem::take(&mut cx.default_global::<Specs>().kept);
    let bound = bind_specs(cx, &kept, mapper, |spec| spec.source != BindingSource::User);
    cx.global_mut::<Specs>().kept = kept;
    bound.into_iter().filter(|bound| *bound).count()
}

/// Runs what was set with [`on_bindings_rebuilt`], if anything.
fn after_rebuild(cx: &mut App) {
    if let Some(hook) = cx.try_global::<AfterRebuild>().map(|hook| hook.0.clone()) {
        hook(cx);
    }
}

/// Clears the live bindings and builds every kept one again, in order: the
/// shell's, the UI kit's, the extensions', the ones installed directly
/// through GPUI, then the user keymap's. Returns, for each kept binding,
/// whether it was bound.
fn rebuild(cx: &mut App, mapper: Option<KeystrokeMapper>) -> Vec<bool> {
    let Cleared { foreign, before } = clear_keeping_foreign(cx);
    let kept = std::mem::take(&mut cx.default_global::<Specs>().kept);
    let mut bound = bind_specs(cx, &kept, mapper, |spec| spec.source != BindingSource::User);
    let foreign_count = foreign.len();
    cx.bind_keys(foreign);
    let user = bind_specs(cx, &kept, mapper, |spec| spec.source == BindingSource::User);
    cx.global_mut::<Specs>().kept = kept;
    for (bound, user) in bound.iter_mut().zip(user) {
        *bound |= user;
    }
    finish_rebuild(cx, before, foreign_count);
    bound
}

/// Clears the live bindings and builds every kept one again, in order: the
/// shell's, the UI kit's, the extensions', the ones installed directly
/// through GPUI, then the user keymap's.
#[doc(hidden)]
pub fn rebuild_bindings(cx: &mut App) {
    rebuild(cx, None);
}

/// [`rebuild_bindings`] through `mapper` instead of the platform's keyboard
/// mapper, so that tests can build for a layout the platform does not have.
#[doc(hidden)]
pub fn rebuild_bindings_with_mapper(cx: &mut App, mapper: KeystrokeMapper) {
    rebuild(cx, Some(mapper));
}

/// The kept bindings, in the order they are built.
#[doc(hidden)]
pub fn binding_specs(cx: &App) -> Vec<BindingSpec> {
    cx.try_global::<Specs>()
        .map(|specs| specs.kept.clone())
        .unwrap_or_default()
}
