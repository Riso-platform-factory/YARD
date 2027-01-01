//! Read-only GPUI inspector for the dev application's windows.
use gpui::{
    Action, AnyElement, App, Context, DivInspectorState, Inspector, InteractiveElement,
    IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window, prelude::FluentBuilder,
};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};
use yard_i18n::t;
use yard_shell::{ClipboardValue, Extension};
use yard_ui::{
    Button, Headline, HeadlineSize, IconName, Label, Space, color, h_flex, ui_font, v_flex,
};

// GPUI's action inventory is linked into the entire debug binary. Its builders
// receive no App, so only allow construction on the UI thread while the dev
// renderer owns the extension. Running without `dev` never installs it.
thread_local! {
    static DEV_EXTENSION: RefCell<Weak<Extension>> = const { RefCell::new(Weak::new()) };
}

struct ToggleInspector;
gpui::register_action!(ToggleInspector);

impl Action for ToggleInspector {
    fn boxed_clone(&self) -> Box<dyn Action> {
        Box::new(Self)
    }

    fn partial_eq(&self, other: &dyn Action) -> bool {
        other.as_any().is::<Self>()
    }

    fn name(&self) -> &'static str {
        Self::name_for_type()
    }

    fn name_for_type() -> &'static str {
        "yard_dev::ToggleInspector"
    }

    fn build(_: gpui::private::serde_json::Value) -> gpui::Result<Box<dyn Action>> {
        gpui::private::anyhow::ensure!(
            DEV_EXTENSION.with_borrow(|extension| extension.upgrade().is_some()),
            "the dev inspector is unavailable"
        );
        Ok(Box::new(Self))
    }
}

pub(super) fn init(cx: &mut App, extension: &Extension) {
    for (locale, catalog) in [
        ("en", include_str!("inspector/en.json")),
        ("vi", include_str!("inspector/vi.json")),
    ] {
        yard_i18n::register(cx, "yard_dev", locale, catalog).expect("valid inspector catalog");
    }
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-alt-i"
    } else {
        "ctrl-alt-i"
    };
    extension.bind_keys(cx, &[(shortcut, Box::new(ToggleInspector), "Shell")]);
    extension.on_action::<ToggleInspector>(cx, |_, window, cx| {
        let handle = window.window_handle();
        cx.defer(move |cx| {
            // Fails only when the window has closed.
            handle
                .update(cx, |_, window, cx| {
                    let _group = tracing::info_span!("inspector-toggle").entered();
                    window.toggle_inspector(cx);
                    tracing::debug!("inspector toggled");
                })
                .ok();
        });
    });

    let extension = Rc::new(extension.clone());
    DEV_EXTENSION.set(Rc::downgrade(&extension));
    cx.set_inspector_renderer(Box::new(move |inspector, window, cx| {
        panel(inspector, window, cx, &extension)
    }));
    cx.register_inspector_element::<DivInspectorState, _, _>(|_, _| {
        |_, state, _, cx| {
            v_flex()
                .gap(Space::S16.rems(cx))
                .child(property("yard_dev.bounds", state.bounds.to_string(), cx))
                .child(property(
                    "yard_dev.content_size",
                    state.content_size.to_string(),
                    cx,
                ))
        }
    });
}

fn property(key: &'static str, value: String, cx: &App) -> impl IntoElement {
    v_flex()
        .gap(Space::S4.rems(cx))
        .child(Label::caption(t(cx, key)).id(key))
        .child(Label::new(value).id((key, "value")))
}

fn panel(
    inspector: &mut Inspector,
    window: &mut Window,
    cx: &mut Context<Inspector>,
    extension: &Extension,
) -> AnyElement {
    let picking = inspector.is_picking();
    let view = cx.weak_entity();
    let mut panel = v_flex()
        .id("dev-inspector")
        .size_full()
        .font(ui_font(cx))
        .bg(color("panel_background", cx).unwrap())
        .border_l_1()
        .border_color(color("border", cx).unwrap())
        .overflow_y_scroll()
        .p(Space::S16.rems(cx))
        .gap(Space::S16.rems(cx))
        .child(Headline::new(t(cx, "yard_dev.title")).size(HeadlineSize::Small))
        .child(
            h_flex()
                .flex_wrap()
                .gap(Space::S8.rems(cx))
                .child(
                    Button::new("pick-element", t(cx, "yard_dev.pick"))
                        .toggle_state(picking)
                        .when(picking, |button| button.start_icon(IconName::Check))
                        .on_click(move |window, cx| {
                            // Fails only when the inspector view is gone.
                            view.update(cx, |inspector, _| {
                                inspector.start_picking();
                                window.refresh();
                            })
                            .ok();
                        }),
                )
                .when(picking, |row| {
                    row.child(Label::caption(t(cx, "yard_dev.hint")).id("pick-hint"))
                }),
        );

    if let Some(id) = inspector.active_element_id() {
        let location = id.path.source_location;
        let source = format!("{}:{}", location.file(), location.line());
        let location_label = Label::new(source.clone()).id("location");
        let extension = extension.clone();
        let copy = Button::new("copy-source", t(cx, "yard_dev.copy")).on_click(move |_, cx| {
            if extension
                .write_clipboard(cx, ClipboardValue::Text(source.clone()))
                .is_err()
            {
                tracing::warn!("could not copy the inspector source location");
            }
        });
        let source_header = h_flex()
            .gap(Space::S8.rems(cx))
            .flex_wrap()
            .child(Label::caption(t(cx, "yard_dev.source")).id("source"))
            .child(copy);
        panel = panel
            .child(
                v_flex()
                    .gap(Space::S4.rems(cx))
                    .child(source_header)
                    .child(location_label),
            )
            .child(property(
                "yard_dev.id",
                format!("{}#{}", id.path.global_id, id.instance_id),
                cx,
            ))
            .children(inspector.render_inspector_states(window, cx));
    }
    panel.into_any_element()
}
