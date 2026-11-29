use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, Styled, Window,
};
use yard_shell::Extension;
use yard_ui::{
    Button, Dropdown, IconButton, IconName, Label, List, ListItem, Modal, ModalView, Section,
    Switch, Tab, TabBar, TextInput, TextInputEvent, Toast, ToastKind, Toolbar, h_flex, v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    let mode = match std::env::var("KEYBOARD_NAV_TOUR").as_deref() {
        Ok("controls") => "controls",
        Ok("modal") => "modal",
        Ok("composites") => "composites",
        _ => return,
    };
    let _group = tracing::info_span!("keyboard-nav-tour-init", mode).entered();
    let tour = ext.clone();
    ext.register(
        cx,
        "keyboard_nav_tour.page",
        &[],
        move |_, _, window, cx| match mode {
            "controls" => cx.new(|cx| Controls::new(tour.clone(), window, cx)).into(),
            "composites" => cx
                .new(|cx| Composites::new(tour.clone(), window, cx))
                .into(),
            _ => cx.new(|_| ModalLaunchers(tour.clone())).into(),
        },
    );
    ext.place_root(cx, "keyboard-nav-tour-page", "keyboard_nav_tour.page");
    tracing::debug!("placed the keyboard navigation tour page");
}

fn activated(
    ext: &Extension,
    control: &'static str,
    detail: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let _group = tracing::info_span!("keyboard-nav-tour-activate", control).entered();
    tracing::debug!(detail, "activated");
    ext.show_toast(
        Toast::new(ToastKind::Info, format!("{control}: {detail}")),
        window,
        cx,
    );
}

struct Controls {
    ext: Extension,
    on: bool,
    choice: usize,
    input: Entity<TextInput>,
}

impl Controls {
    fn new(ext: Extension, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextInput::new(window, cx)
                .label("Tour input")
                .placeholder("Type and press Enter")
        });
        cx.subscribe_in(&input, window, |this, input, event, window, cx| {
            if matches!(event, TextInputEvent::Confirmed) {
                let text = input.read(cx).text().to_owned();
                activated(&this.ext, "Text input", &text, window, cx);
            }
        })
        .detach();
        Self {
            ext,
            on: false,
            choice: 0,
            input,
        }
    }
}

const OPTIONS: [&str; 3] = ["Alpha", "Beta", "Gamma"];

struct Composites {
    ext: Extension,
    selected: usize,
    rows: [FocusHandle; 5],
    input: Entity<TextInput>,
}

impl Composites {
    fn new(ext: Extension, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            ext,
            selected: 0,
            rows: std::array::from_fn(|_| cx.focus_handle()),
            input: cx.new(|cx| TextInput::new(window, cx).label("Tour input")),
        }
    }
}

impl Render for Composites {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering keyboard navigation composites");
        let tabs = TabBar::new("tour-tabs").tabs(
            OPTIONS
                .into_iter()
                .enumerate()
                .map(|(index, label)| {
                    let view = cx.weak_entity();
                    Tab::new(index, label)
                        .selected(index == self.selected)
                        .on_click(move |_, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.selected = index;
                                cx.notify();
                            });
                        })
                })
                .collect(),
        );
        let list = List::new()
            .id("tour-list")
            .children(self.rows.iter().enumerate().map(|(index, focus)| {
                let ext = self.ext.clone();
                let label = format!("Row {}", index + 1);
                ListItem::new(index)
                    .track_focus(focus)
                    .child(Label::new(label.clone()))
                    .on_click(move |window, cx| activated(&ext, "List", &label, window, cx))
            }));
        let toolbar = Toolbar::new("tour-toolbar")
            .aria_label("Tour toolbar")
            .children(["One", "Two", "Three"].map(|label| {
                let ext = self.ext.clone();
                Button::new(label, label)
                    .on_click(move |window, cx| activated(&ext, "Toolbar", label, window, cx))
            }));
        // Prefix each region's tab-index path so nested groups follow visual order.
        let region = |index| {
            h_flex()
                .tab_index(index)
                .tab_stop(false)
                .tab_group()
                .w_full()
        };
        v_flex()
            .size_full()
            .gap_4()
            .p_4()
            .child(region(0).child(tabs))
            .child(region(1).child(list))
            .child(
                h_flex()
                    .gap_4()
                    .child(region(2).child(toolbar))
                    .child(region(3).child(h_flex().w_64().child(self.input.clone()))),
            )
    }
}

impl Render for Controls {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering keyboard navigation controls");
        let button = self.ext.clone();
        let icon = self.ext.clone();
        v_flex()
            .size_full()
            .items_start()
            .gap_4()
            .p_4()
            .child(
                Button::new("tour-button", "Button").on_click(move |window, cx| {
                    activated(&button, "Button", "pressed", window, cx);
                }),
            )
            .child(
                IconButton::new("tour-icon", IconName::Plus)
                    .aria_label("Add")
                    .on_click(move |window, cx| {
                        activated(&icon, "Icon button", "pressed", window, cx);
                    }),
            )
            .child(Switch::new("tour-switch", "Preview", self.on).on_toggle({
                let view = cx.weak_entity();
                move |on, window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.on = on;
                        activated(
                            &this.ext,
                            "Switch",
                            if on { "on" } else { "off" },
                            window,
                            cx,
                        );
                        cx.notify();
                    });
                }
            }))
            .child(
                Dropdown::new(
                    "tour-dropdown",
                    "Choice",
                    OPTIONS.map(Into::into).to_vec(),
                    Some(self.choice),
                )
                .on_select({
                    let view = cx.weak_entity();
                    move |choice, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.choice = choice;
                            activated(&this.ext, "Dropdown", OPTIONS[choice], window, cx);
                            cx.notify();
                        });
                    }
                }),
            )
            .child(v_flex().w_64().child(self.input.clone()))
            .child(Button::new("tour-disabled", "Disabled").disabled(true))
    }
}

struct ModalLaunchers(Extension);

impl Render for ModalLaunchers {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering keyboard navigation modal launchers");
        v_flex().size_full().p_4().gap_4().items_start().children(
            [
                ("tour-open-fields", "Open modal with fields", true),
                ("tour-open-empty", "Open modal without controls", false),
            ]
            .map(|(id, label, with_fields)| {
                let ext = self.0.clone();
                Button::new(id, label).on_click(move |window, cx| {
                    ext.toggle_modal(window, cx, |window, cx| {
                        let input = |label, window: &mut Window, cx: &mut Context<TourModal>| {
                            cx.new(|cx| TextInput::new(window, cx).label(label).placeholder(label))
                        };
                        TourModal {
                            focus: cx.focus_handle(),
                            fields: with_fields.then(|| {
                                [
                                    input("First field", window, cx),
                                    input("Second field", window, cx),
                                ]
                            }),
                        }
                    });
                })
            }),
        )
    }
}

struct TourModal {
    focus: FocusHandle,
    fields: Option<[Entity<TextInput>; 2]>,
}

impl EventEmitter<DismissEvent> for TourModal {}
impl ModalView for TourModal {}
impl Focusable for TourModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TourModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering keyboard navigation modal");
        let content = if let Some(fields) = &self.fields {
            let view = cx.weak_entity();
            v_flex().gap_4().children(fields.iter().cloned()).child(
                Button::new("tour-modal-done", "Done").on_click(move |_, cx| {
                    let _ = view.update(cx, |_, cx| cx.emit(DismissEvent));
                }),
            )
        } else {
            v_flex().child(Label::new(
                "This modal has no controls. Press Escape to close.",
            ))
        };
        Modal::new("tour-modal")
            .aria_label(if self.fields.is_some() {
                "Modal with fields"
            } else {
                "Modal without controls"
            })
            .track_focus(&self.focus)
            .section(Section::new().child(content))
    }
}
