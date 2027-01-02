//! Builds every binding again when the keyboard layout changes.

use super::bindings::rebuild;
use gpui::{App, Global};

/// The layout the bindings were last built for.
struct Layout {
    id: String,
    equivalents: Option<Vec<(char, char)>>,
}

impl Global for Layout {}

fn current_equivalents(cx: &App) -> Option<Vec<(char, char)>> {
    cx.keyboard_mapper()
        .get_key_equivalents()
        .map(|equivalents| equivalents.iter().map(|(&from, &to)| (from, to)).collect())
}

fn sorted(equivalents: Option<&[(char, char)]>) -> Option<Vec<(char, char)>> {
    equivalents.map(|equivalents| {
        let mut equivalents = equivalents.to_vec();
        equivalents.sort_unstable();
        equivalents
    })
}

/// Remembers the current keyboard layout and rebuilds every binding when it
/// changes. What was set with [`crate::on_bindings_rebuilt`] runs after each
/// such rebuild.
pub fn watch_keyboard_layout(cx: &mut App) {
    let id = cx.keyboard_layout().id().to_owned();
    let name = cx.keyboard_layout().name().to_owned();
    let _group = tracing::info_span!("keyboard-layout", layout = id.as_str()).entered();
    tracing::debug!(id = id.as_str(), name = name.as_str(), "current layout");
    let equivalents = sorted(current_equivalents(cx).as_deref());
    cx.set_global(Layout { id, equivalents });
    cx.on_keyboard_layout_change(layout_changed).detach();
}

/// Reads the current keyboard layout and rebuilds every binding if it
/// changed what they are built from: the layout id on Windows, the key
/// equivalents elsewhere, as Zed does.
pub fn layout_changed(cx: &mut App) {
    let id = cx.keyboard_layout().id().to_owned();
    let name = cx.keyboard_layout().name().to_owned();
    let equivalents = current_equivalents(cx);
    apply_layout_change(cx, &id, &name, equivalents.as_deref());
}

/// [`layout_changed`] with a given layout, so that tests can simulate a
/// change on a platform whose layout is fixed.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn layout_changed_with(
    cx: &mut App,
    id: &str,
    name: &str,
    equivalents: Option<&[(char, char)]>,
) {
    apply_layout_change(cx, id, name, equivalents);
}

fn apply_layout_change(cx: &mut App, id: &str, name: &str, equivalents: Option<&[(char, char)]>) {
    let equivalents = sorted(equivalents);
    let Some(layout) = cx.try_global::<Layout>() else {
        tracing::trace!(layout = id, "keyboard layout not watched");
        return;
    };
    let changed = if cfg!(target_os = "windows") {
        layout.id != id
    } else {
        // TODO(keyboard-layouts): map Linux layouts once GPUI's Linux mapper does (stability roadmap S14).
        // On Linux the pinned GPUI mapper is a dummy that reports no key
        // equivalents, so a layout change there never counts.
        // https://github.com/Riso-platform-factory/YARD/issues/65
        layout.equivalents != equivalents
    };
    if !changed {
        tracing::trace!(layout = id, "keyboard layout unchanged");
        return;
    }
    let _group = tracing::info_span!("keyboard-layout-change", layout = id).entered();
    tracing::debug!(id, name, "layout changed");
    let layout = cx.global_mut::<Layout>();
    layout.id = id.to_owned();
    layout.equivalents = equivalents;
    rebuild(cx, None);
}
