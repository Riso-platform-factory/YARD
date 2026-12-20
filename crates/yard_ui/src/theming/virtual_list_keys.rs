use gpui::{Action, App};
use yard_keymap::{BindingSource, BindingSpec};

pub(crate) const KEY_CONTEXT: &str = "YardVirtualList";

gpui::actions!(
    yard_virtual_list,
    [
        MoveUp,
        MoveDown,
        PageUp,
        PageDown,
        MoveFirst,
        MoveLast,
        Activate,
        ControlNext,
        ControlPrevious,
        ControlEscape
    ]
);

pub(super) fn bind_keys(cx: &mut App) {
    let mut keys: Vec<(&str, Box<dyn Action>)> = vec![
        ("tab", Box::new(ControlNext)),
        ("shift-tab", Box::new(ControlPrevious)),
        ("escape", Box::new(ControlEscape)),
        ("up", Box::new(MoveUp)),
        ("down", Box::new(MoveDown)),
        ("pageup", Box::new(PageUp)),
        ("pagedown", Box::new(PageDown)),
        ("home", Box::new(MoveFirst)),
        ("end", Box::new(MoveLast)),
        ("ctrl-home", Box::new(MoveFirst)),
        ("ctrl-end", Box::new(MoveLast)),
    ];
    if cfg!(target_os = "macos") {
        keys.push(("cmd-up", Box::new(MoveFirst)));
        keys.push(("cmd-down", Box::new(MoveLast)));
    }
    keys.push(("enter", Box::new(Activate)));
    keys.push(("space", Box::new(Activate)));
    yard_keymap::register_bindings(
        cx,
        keys.into_iter()
            .map(|(key, action)| {
                BindingSpec::new(key, action, Some(KEY_CONTEXT), BindingSource::Ui)
            })
            .collect(),
    );
}
