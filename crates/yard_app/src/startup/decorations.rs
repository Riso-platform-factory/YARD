use gpui::{App, WindowDecorations};
use yard_settings::Settings;

#[derive(
    Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
enum Decorations {
    #[default]
    Client,
    Server,
}

/// Window
#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(default)]
#[schemars(extend("x-yard-page" = "appearance", "x-yard-groups" = [
    {"key": "window", "fields": ["decorations"]}
]))]
struct WindowSettings {
    /// Who draws the frame and the window buttons. Some desktops do not offer a frame of their own.
    decorations: Decorations,
}

impl Settings for WindowSettings {
    const KEY: &'static str = "window";
}

pub fn register(cx: &mut App) {
    yard_settings::register_described::<WindowSettings>(cx);
    let mut last = yard_settings::get::<WindowSettings>(cx).decorations;
    yard_settings::observe::<WindowSettings>(cx, move |cx| {
        let decorations = yard_settings::get::<WindowSettings>(cx).decorations;
        if decorations == last {
            return;
        }
        last = decorations;
        let windows = cx.windows();
        let _group = tracing::info_span!(
            "window-decorations",
            decorations = match decorations {
                Decorations::Client => "client",
                Decorations::Server => "server",
            },
            windows = windows.len()
        )
        .entered();
        let requested = window_decorations(cx);
        for window in windows {
            // A window may have closed since the handles were collected.
            window
                .update(cx, |_, window, _| window.request_decorations(requested))
                .ok();
        }
        tracing::debug!("requested");
    })
    .detach();
}

pub fn window_decorations(cx: &App) -> WindowDecorations {
    // A caller may open a window without YARD's startup.
    let decorations = yard_settings::try_get::<WindowSettings>(cx)
        .map(|settings| settings.decorations)
        .unwrap_or_default();
    match decorations {
        Decorations::Client => WindowDecorations::Client,
        Decorations::Server => WindowDecorations::Server,
    }
}
