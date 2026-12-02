use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled,
    Window, div,
};
use yard_shell::Extension;
use yard_ui::{Button, ContextMenuExt, Menu, MenuButton, Popover, TextArea, TextField, TextInput};

gpui::actions!(context_menu_tour, [Rename]);

pub fn init(cx: &mut App, extension: &Extension) {
    if std::env::var("CONTEXT_MENU_TOUR").as_deref() != Ok("1") {
        return;
    }
    let _group = tracing::info_span!("context-menu-tour-init").entered();
    extension.register(cx, "context_menu_tour.card", &[], |_, _, window, cx| {
        cx.new(|cx| Tour {
            focus: cx.focus_handle().tab_stop(true),
            last: "No menu event",
            by_date: false,
            field: cx.new(|cx| TextField::new(window, cx).placeholder("Single-line text")),
            area: cx.new(|cx| TextArea::new(window, cx).placeholder("Multi-line text")),
        })
        .into()
    });
    extension.place_root(cx, "context-menu-tour", "context_menu_tour.card");
    tracing::debug!("placed the context menu tour card");
}

struct Tour {
    focus: FocusHandle,
    last: &'static str,
    by_date: bool,
    field: Entity<TextField>,
    area: Entity<TextArea>,
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        let by_date = self.by_date;
        let card = cx.entity().downgrade();
        let configure = {
            let card = card.clone();
            move |menu: Menu| {
                let name = card.clone();
                let date = card.clone();
                let mail = card.clone();
                menu.action("Rename", Box::new(Rename), Some(focus.clone()))
                    .action_disabled("Delete", Box::new(Rename), None, true)
                    .separator()
                    .header("Sort by")
                    .check("Name", !by_date, move |_, cx| {
                        name.update(cx, |tour, cx| {
                            tour.by_date = false;
                            tour.last = "Sorted by name";
                            cx.notify();
                        })
                        .ok();
                    })
                    .check("Date", by_date, move |_, cx| {
                        date.update(cx, |tour, cx| {
                            tour.by_date = true;
                            tour.last = "Sorted by date";
                            cx.notify();
                        })
                        .ok();
                    })
                    .submenu("Share", move |menu| {
                        menu.entry("Mail", move |_, cx| {
                            mail.update(cx, |tour, cx| {
                                tour.last = "Shared by mail";
                                cx.notify();
                            })
                            .ok();
                        })
                    })
            }
        };
        div()
            .p_4()
            .gap_2()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("context-menu-tour-target")
                    .role(gpui::accesskit::Role::Button)
                    .aria_label("File actions")
                    .px_2()
                    .py_1()
                    .track_focus(&self.focus)
                    .on_action(cx.listener(|tour, _: &Rename, _, cx| {
                        tour.last = "Renamed";
                        cx.notify();
                    }))
                    .context_menu({
                        let configure = configure.clone();
                        move |menu, _, _| configure(menu)
                    })
                    .child("Right-click for file actions"),
            )
            .child(
                MenuButton::new("context-tour-menu", "Actions")
                    .menu(move |_, _| configure(Menu::new("context-tour-menu"))),
            )
            .child(Popover::new(
                "context-tour-popover",
                Button::new("context-tour-preview", "Preview"),
                |window, cx| {
                    cx.new(|cx| Preview {
                        focus: cx.focus_handle(),
                        input: cx.new(|cx| TextInput::new(window, cx).placeholder("Preview text")),
                    })
                },
            ))
            .child(self.field.clone())
            .child(self.area.clone())
            .child(self.last)
    }
}

struct Preview {
    focus: FocusHandle,
    input: Entity<TextInput>,
}
impl EventEmitter<DismissEvent> for Preview {}
impl Focusable for Preview {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let preview = cx.entity().downgrade();
        div()
            .id("context-tour-preview-card")
            .role(gpui::accesskit::Role::Dialog)
            .aria_label("Preview")
            .track_focus(&self.focus)
            .p_2()
            .child(self.input.clone())
            .child(
                Button::new("context-tour-done", "Done").on_click(move |_, cx| {
                    preview.update(cx, |_, cx| cx.emit(DismissEvent)).ok();
                }),
            )
    }
}
