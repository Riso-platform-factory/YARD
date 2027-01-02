use super::items;
use gpui::{App, Div, Stateful, Window};
use yard_settings::{Settings, WriteRefusal};
use yard_ui::{ContextMenuExt, Menu};

/// Status bar
#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(default)]
#[schemars(extend("x-yard-page" = "appearance"))]
struct StatusBarSettings {
    /// Remove an item ID from this list to show it in the status bar again.
    hidden_items: Vec<String>,
}

impl Settings for StatusBarSettings {
    const KEY: &'static str = "status_bar";
}

pub(super) fn register(cx: &mut App) {
    if !yard_settings::is_initialized(cx)
        || yard_settings::try_get::<StatusBarSettings>(cx).is_some()
    {
        return;
    }
    yard_settings::register_described::<StatusBarSettings>(cx);
    yard_settings::observe::<StatusBarSettings>(cx, |cx| {
        let _group =
            tracing::info_span!("items-hidden-by-user", count = hidden(cx).len()).entered();
        items::user_visibility_changed(cx);
        tracing::debug!("applied");
    })
    .detach();
}

pub(super) fn hidden(cx: &App) -> &[String] {
    yard_settings::try_get::<StatusBarSettings>(cx).map_or(&[], |settings| &settings.hidden_items)
}

pub(super) fn attach(element: Stateful<Div>, cx: &App) -> Stateful<Div> {
    if yard_settings::try_get::<StatusBarSettings>(cx).is_some() {
        element.context_menu(build)
    } else {
        element
    }
}

fn build(mut menu: Menu, _: &mut Window, cx: &mut App) -> Menu {
    let hidden = hidden(cx);
    for item in items::status_items(cx) {
        let id = item.id().to_owned();
        menu = menu.check(item.name(), !hidden.contains(&id), move |_, cx| {
            toggle(cx, id.clone());
        });
    }
    menu
}

fn toggle(cx: &mut App, id: String) {
    yard_settings::update_value(cx, StatusBarSettings::KEY, "hidden_items", move |value| {
        let ids = value.as_array_mut().ok_or(WriteRefusal::TypeMismatch)?;
        let before = ids.len();
        ids.retain(|item| item != &id);
        if ids.len() == before {
            ids.push(id.clone().into());
        }
        Ok(())
    })
    .detach();
}
