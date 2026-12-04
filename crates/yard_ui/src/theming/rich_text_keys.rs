use crate::text_area::actions::*;
use gpui::{Action, App};
use yard_keymap::{BindingSource, BindingSpec};

pub(crate) const KEY_CONTEXT: &str = "RichText";
gpui::actions!(rich_text, [ClearSelection]);

/// Registers the read-only selection shortcuts in the rich text focus context.
pub fn bind_rich_text_keys(cx: &mut App) {
    let mut bindings: Vec<(&str, Box<dyn Action>)> = vec![
        ("escape", Box::new(ClearSelection)),
        ("shift-left", Box::new(SelectLeft)),
        ("shift-right", Box::new(SelectRight)),
        ("shift-up", Box::new(SelectUp)),
        ("shift-down", Box::new(SelectDown)),
    ];
    #[cfg(target_os = "macos")]
    bindings.extend::<[(&str, Box<dyn Action>); _]>([
        ("alt-shift-left", Box::new(SelectWordLeft)),
        ("alt-shift-right", Box::new(SelectWordRight)),
        ("cmd-shift-left", Box::new(SelectRowStart)),
        ("cmd-shift-right", Box::new(SelectRowEnd)),
        ("ctrl-shift-a", Box::new(SelectRowStart)),
        ("ctrl-shift-e", Box::new(SelectRowEnd)),
        ("cmd-shift-up", Box::new(SelectTextStart)),
        ("cmd-shift-down", Box::new(SelectTextEnd)),
        ("cmd-a", Box::new(SelectAll)),
        ("cmd-c", Box::new(Copy)),
    ]);
    #[cfg(not(target_os = "macos"))]
    bindings.extend::<[(&str, Box<dyn Action>); _]>([
        ("ctrl-shift-left", Box::new(SelectWordLeft)),
        ("ctrl-shift-right", Box::new(SelectWordRight)),
        ("shift-home", Box::new(SelectRowStart)),
        ("shift-end", Box::new(SelectRowEnd)),
        ("ctrl-shift-home", Box::new(SelectTextStart)),
        ("ctrl-shift-end", Box::new(SelectTextEnd)),
        ("ctrl-a", Box::new(SelectAll)),
        ("ctrl-c", Box::new(Copy)),
    ]);
    yard_keymap::register_bindings(
        cx,
        bindings
            .into_iter()
            .map(|(key, action)| {
                BindingSpec::new(key, action, Some(KEY_CONTEXT), BindingSource::Ui)
            })
            .collect(),
    );
}
