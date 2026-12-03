use super::{page, row, section, specimen};
use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, Styled, WeakEntity, Window,
    prelude::FluentBuilder,
};
use yard_ui::{
    ActionRow, Button, Headline, HeadlineSize, IconName, Label, Menu, MenuButton, Popover, Space,
    StatusLine, Toast, ToastKind, ToastLayer, v_flex,
};

const TOASTS: [(&str, &str, ToastKind); 4] = [
    ("info", "Info", ToastKind::Info),
    ("warning", "Warning", ToastKind::Warning),
    ("error", "Error", ToastKind::Error),
    ("action", "With action", ToastKind::Info),
];

pub(super) enum Overlays {
    Menu {
        checks: [bool; 2],
        status: &'static str,
        open: bool,
    },
    Popover {
        open: bool,
    },
    Toast([Entity<ToastLayer>; TOASTS.len()]),
}

impl Overlays {
    pub(super) fn new(page: &str, cx: &mut Context<Self>) -> Self {
        match page {
            "menu" | "menu-open" => Self::Menu {
                checks: [true, false],
                status: "Choose an item",
                open: page == "menu-open",
            },
            "popover" | "popover-open" => Self::Popover {
                open: page == "popover-open",
            },
            "toast" => Self::Toast(TOASTS.map(|(id, _, kind)| {
                cx.new(|cx| {
                    let mut layer = ToastLayer::new();
                    layer.show_toast(toast(id, kind, cx.weak_entity()), cx);
                    layer
                })
            })),
            _ => unreachable!("unknown overlay page: {page}"),
        }
    }
}

impl Render for Overlays {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (name, title, groups) = match self {
            Self::Menu {
                checks,
                status,
                open,
            } => (
                if *open { "menu-open" } else { "menu" },
                "Menu",
                menus(*checks, status, *open, cx),
            ),
            Self::Popover { open } => (
                if *open { "popover-open" } else { "popover" },
                "Popover",
                popovers(*open, cx),
            ),
            Self::Toast(layers) => ("toast", "Toast", toasts(layers, cx)),
        };
        page(name, title, groups, cx)
    }
}

fn menus(checks: [bool; 2], status: &'static str, open: bool, cx: &Context<Overlays>) -> gpui::Div {
    if open {
        return section(
            "Entries",
            MenuButton::new("expanded-menu", "Options")
                .initially_open()
                .menu(|_, _| {
                    Menu::new("expanded-menu")
                        .header("View")
                        .check("Line numbers", true, |_, _| {})
                        .entry("Unavailable", |_, _| {})
                        .disabled(true)
                        .separator()
                        .submenu("Sort by", |menu| {
                            menu.entry("Name", |_, _| {}).entry("Date", |_, _| {})
                        })
                        .expand_first_submenu()
                }),
            cx,
        );
    }
    let examples = [
        ("basic", "Basic"),
        ("check", "Check items"),
        ("submenu", "Submenu"),
        ("disabled", "Disabled item"),
    ];
    let triggers = row(cx).children(examples.into_iter().map(|(id, label)| {
        let page = cx.weak_entity();
        specimen(
            "menu",
            id,
            MenuButton::new(id, label).menu(move |_, _| {
                let menu = Menu::new(id);
                let choose = |message| menu_choice(page.clone(), message, None);
                match id {
                    "basic" => menu
                        .header("File")
                        .entry("New tab", choose("New tab chosen"))
                        .icon(IconName::Plus)
                        .separator()
                        .action("Close Window", Box::new(yard_ui::CloseWindow), None),
                    "check" => menu
                        .check(
                            "Line numbers",
                            checks[0],
                            menu_choice(page.clone(), "Line numbers toggled", Some(0)),
                        )
                        .check(
                            "Word wrap",
                            checks[1],
                            menu_choice(page.clone(), "Word wrap toggled", Some(1)),
                        ),
                    "submenu" => menu.submenu("Sort by", |menu| {
                        menu.entry("Name", choose("Name chosen"))
                            .entry("Date", choose("Date chosen"))
                    }),
                    _ => menu
                        .entry("Copy", choose("Copy chosen"))
                        .entry("Paste", choose("Paste chosen"))
                        .disabled(true),
                }
            }),
        )
    }));
    section(
        "Entries",
        v_flex()
            .items_start()
            .gap(Space::S4.rems(cx))
            .child(triggers)
            .child(StatusLine::new(status)),
        cx,
    )
}

fn menu_choice(
    page: WeakEntity<Overlays>,
    message: &'static str,
    toggle: Option<usize>,
) -> impl Fn(&mut Window, &mut App) + 'static {
    move |_, cx| {
        let _ = page.update(cx, |page, cx| {
            if let Overlays::Menu { checks, status, .. } = page {
                *status = message;
                if let Some(index) = toggle {
                    checks[index] = !checks[index];
                }
                cx.notify();
            }
        });
    }
}

fn popovers(open: bool, cx: &App) -> gpui::Div {
    let examples = [
        ("default", "Default"),
        ("actions", "With actions"),
        ("disabled", "Disabled"),
    ];
    section(
        "Triggers",
        row(cx).children(examples.into_iter().map(|(id, label)| {
            let trigger = Button::new(id, label).disabled(id == "disabled");
            let popover = Popover::new(id, trigger, move |_, cx| {
                cx.new(|cx| PopoverBody {
                    focus: cx.focus_handle(),
                    actions: id == "actions",
                })
            });
            specimen(
                "popover",
                id,
                popover.when(open && id == "actions", Popover::initially_open),
            )
        })),
        cx,
    )
}

struct PopoverBody {
    focus: FocusHandle,
    actions: bool,
}

impl Focusable for PopoverBody {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for PopoverBody {}

impl Render for PopoverBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex()
            .id("popover-body")
            .debug_selector(|| "gallery-popover-body".into())
            .track_focus(&self.focus)
            .p(Space::S16.rems(cx))
            .gap(Space::S8.rems(cx))
            .child(Headline::new("Preview").size(HeadlineSize::Small))
            .child(Label::new("Popover content"));
        if self.actions {
            let close = cx.weak_entity();
            body = body.child(ActionRow::new().child(
                Button::new("dismiss-popover", "Done").on_click(move |_, cx| {
                    let _ = close.update(cx, |_, cx| cx.emit(DismissEvent));
                }),
            ));
        }
        body
    }
}

fn toast(id: &'static str, kind: ToastKind, layer: WeakEntity<ToastLayer>) -> Toast {
    match id {
        "info" => Toast::new(kind, "Settings saved"),
        "warning" => Toast::new(kind, "Storage is almost full"),
        "error" => Toast::new(kind, "Could not connect"),
        "action" => Toast::new(kind, "File archived").action("Undo", move |_, cx| {
            let _ = layer.update(cx, |layer, cx| {
                layer.show_toast(Toast::new(ToastKind::Info, "File restored"), cx);
            });
        }),
        _ => unreachable!("unknown toast specimen: {id}"),
    }
}

fn toasts(layers: &[Entity<ToastLayer>; TOASTS.len()], cx: &App) -> gpui::Div {
    section(
        "Messages",
        row(cx).children(TOASTS.into_iter().zip(layers.iter().cloned()).map(
            |((id, label, kind), layer)| {
                let replay = layer.downgrade();
                specimen(
                    "toast",
                    id,
                    v_flex()
                        .items_start()
                        .w(Space::S48.rems(cx) * 7.)
                        .max_w_full()
                        .gap(Space::S4.rems(cx))
                        .child(Button::new(id, label).on_click(move |_, cx| {
                            let _ = replay.update(cx, |layer, cx| {
                                layer.show_toast(toast(id, kind, cx.weak_entity()), cx)
                            });
                        }))
                        .child(
                            v_flex()
                                .relative()
                                .w_full()
                                .h(Space::S48.rems(cx) * 2.)
                                .child(layer),
                        ),
                )
            },
        )),
        cx,
    )
}
