mod panel;
mod store;

use gpui::{App, AppContext, MenuItem};
use panel::TaskPanel;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use store::TaskList;
use yard_i18n::{t, t_with};
use yard_settings::Settings;
use yard_shell::{Extension, Quit, ShowApp, Tray, TrayIcon, TrayStatus};

#[derive(Clone, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(default)]
struct TaskSettings {
    show_done: bool,
}

impl Default for TaskSettings {
    fn default() -> Self {
        Self { show_done: true }
    }
}

impl Settings for TaskSettings {
    const KEY: &'static str = "tasks";
}

pub fn init(cx: &mut App, ext: &Extension) {
    let _span = tracing::info_span!("pocket-tasks-init").entered();

    for (locale, catalog) in [
        ("en", include_str!("../locales/en.json")),
        ("vi", include_str!("../locales/vi.json")),
    ] {
        ext.register_strings(cx, locale, catalog)
            .expect("valid tasks catalog");
    }
    ext.register_editable_settings::<TaskSettings>(cx);
    ext.migrate_data(cx, store::MIGRATIONS);

    let model = cx.new(|cx| TaskList::new(ext.clone(), cx));
    let extension = ext.clone();
    ext.register(cx, "tasks.list", &[], move |_, _, window, cx| {
        let panel = cx.new(|cx| TaskPanel::new(window, extension.clone(), model.clone(), cx));
        extension.on_view_close_request(
            &panel,
            window,
            cx,
            TaskPanel::revision,
            TaskPanel::close_request,
        );
        cx.new(|_| yard_ui::CardScroll::new(panel)).into()
    });
    ext.place_root(cx, "task-list", "tasks.list");

    ext.on_tray_activate(cx, yard_shell::show_app);
    let keep_alive = ext.clone();
    ext.on_tray_status(cx, move |status, cx| {
        keep_alive.set_keep_alive(status == TrayStatus::Shown, cx);
    });
    if update_tray(ext, cx) {
        let extension = ext.clone();
        yard_i18n::on_locale_change(cx, move |cx| {
            update_tray(&extension, cx);
        });
    }

    tracing::debug!("registered task list");
}

fn update_tray(ext: &Extension, cx: &mut App) -> bool {
    let tray = Tray::new(TrayIcon::png(include_bytes!("../tray.png")).template(true))
        .tooltip(t(cx, "tasks.title"))
        .menu(vec![
            MenuItem::action(
                t_with(
                    cx,
                    "yard_shell.tray.show",
                    &[("name", t(cx, "tasks.title").as_str())],
                ),
                ShowApp,
            ),
            MenuItem::action(t(cx, "yard_shell.tray.quit"), Quit),
        ]);
    ext.set_tray(tray, cx).is_ok()
}
