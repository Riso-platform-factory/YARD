//! Startup registration for the numeric editor's additional keys.

use gpui::App;
use yard_keymap::{BindingSource, BindingSpec, register_bindings};

gpui::actions!(
    number_field,
    [
        NumberIncrease,
        NumberDecrease,
        NumberLargeIncrease,
        NumberLargeDecrease
    ]
);

/// Registers numeric stepping keys in the NumberField context.
pub fn bind_number_field_keys(cx: &mut App) {
    let keys: [(&str, Box<dyn gpui::Action>); 4] = [
        ("up", Box::new(NumberIncrease)),
        ("down", Box::new(NumberDecrease)),
        ("pageup", Box::new(NumberLargeIncrease)),
        ("pagedown", Box::new(NumberLargeDecrease)),
    ];
    let _span = tracing::info_span!("number-field-keys").entered();
    register_bindings(
        cx,
        keys.into_iter()
            .map(|(key, action)| {
                tracing::debug!(key, action = action.name(), "binding number field key");
                BindingSpec::new(key, action, Some("NumberField"), BindingSource::Ui)
            })
            .collect(),
    );
}
