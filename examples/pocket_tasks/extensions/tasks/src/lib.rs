mod panel;
mod store;

use gpui::{App, AppContext, MenuItem, PromptButton, PromptLevel, WeakEntity};
use panel::TaskPanel;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use store::TaskList;
use yard_i18n::t;
use yard_settings::Settings;
use yard_shell::{
    CloseDecision, CloseIntent, CloseOutcome, Extension, Prompt, Quit, Tray, TrayIcon, TrayStatus,
};

gpui::actions!(tasks, [Show]);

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
    let panels = Rc::new(RefCell::new(BTreeMap::new()));
    let registered_panels = panels.clone();
    let panel_model = model.clone();
    let extension = ext.clone();
    ext.register(cx, "tasks.list", &[], move |_, _, window, cx| {
        let panel = cx.new(|cx| TaskPanel::new(window, extension.clone(), panel_model.clone(), cx));
        registered_panels
            .borrow_mut()
            .insert(window.window_handle().window_id(), panel.downgrade());
        cx.new(|_| yard_ui::CardScroll::new(panel)).into()
    });
    ext.place_root(cx, "task-list", "tasks.list");
    cx.on_window_closed({
        let panels = panels.clone();
        move |_, id| {
            panels.borrow_mut().remove(&id);
        }
    })
    .detach();

    let revision_panels = panels.clone();
    ext.on_close_request_with_revision(
        cx,
        move |window, cx| {
            revision_panels
                .borrow()
                .get(&window.window_handle().window_id())
                .and_then(|panel| panel.upgrade())
                .map_or(0, |panel| panel.read(cx).revision())
        },
        move |intent, window, cx| {
            let panel = panels
                .borrow()
                .get(&window.window_handle().window_id())
                .cloned();
            let draft = draft_revision(panel.as_ref(), cx);
            let failures = (intent == CloseIntent::Quit || cx.windows().len() == 1)
                .then(|| model.read(cx).failures());
            let model = model.clone();
            let wait = move |cx: &mut App| {
                let failures = failures?;
                model.update(cx, |model, cx| {
                    model.wait_for_writes(
                        failures,
                        move |cx| {
                            let current = draft_revision(panel.as_ref(), cx);
                            current.is_none() || current == draft
                        },
                        cx,
                    )
                })
            };
            if draft.is_none() {
                return wait(cx).map_or(CloseDecision::Allow, CloseDecision::Wait);
            }
            CloseDecision::prompt(
                Prompt::with_buttons(
                    PromptLevel::Warning,
                    t(cx, "tasks.close.message"),
                    vec![
                        PromptButton::new(t(cx, "tasks.close.keep")),
                        PromptButton::new(t(cx, "tasks.close.discard")),
                    ],
                )
                .default_answer(0),
                move |answer, _, cx| match answer {
                    Some(1) => wait(cx).map_or(CloseOutcome::Allow, CloseOutcome::Wait),
                    _ => CloseOutcome::Cancel,
                },
            )
        },
    );

    yard_shell::set_app_action_handler(cx, |_: &Show, cx| {
        // Tray dispatch may already be updating the target window.
        cx.defer(|cx| {
            cx.activate(true);
            let windows = cx.windows();
            let target = cx
                .active_window()
                .filter(|active| windows.contains(active))
                .or_else(|| windows.first().copied());
            if let Some(target) = target {
                let _ = target.update(cx, |_, window, cx| yard_shell::activate_window(window, cx));
            } else {
                yard_shell::reopen(cx);
            }
        });
    });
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

    tracing::debug!("registered task list and close guard");
}

fn draft_revision(panel: Option<&WeakEntity<TaskPanel>>, cx: &App) -> Option<u64> {
    panel
        .and_then(|panel| panel.upgrade())
        .and_then(|panel| panel.read(cx).draft_revision(cx))
}

fn update_tray(ext: &Extension, cx: &mut App) -> bool {
    let tray = Tray::new(TrayIcon::png(include_bytes!("../tray.png")).template(true))
        .tooltip(t(cx, "tasks.title"))
        .menu(vec![
            MenuItem::action(t(cx, "tasks.tray.show"), Show),
            MenuItem::action(t(cx, "tasks.tray.quit"), Quit),
        ]);
    ext.set_tray(tray, cx).is_ok()
}
