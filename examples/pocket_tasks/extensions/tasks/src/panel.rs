use gpui::{
    App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement,
    PromptButton, PromptLevel, Render, Role, SharedString, Styled, Subscription, Window, div,
};
use yard_i18n::{t, t_with};
use yard_shell::{CloseDecision, CloseIntent, CloseOutcome, Extension, Prompt};
use yard_ui::{
    ActionRow, Button, ButtonStyle, Card, CardScroll, CheckState, Checkbox, Dropdown, Headline,
    HeadlineSize, IconButton, IconName, Label, List, ListItem, Space, TextField, TextInput,
    TextInputEvent, Toolbar, Tooltip,
    feedback::{Callout, Severity},
    v_flex,
};

use crate::{
    TaskSettings,
    store::{Change, Item, TaskList},
};

#[derive(Clone, Copy, Default)]
enum Filter {
    #[default]
    All,
    Open,
    Done,
}

impl Filter {
    const OPTIONS: [(Self, &str); 3] = [
        (Self::All, "tasks.filter.all"),
        (Self::Open, "tasks.filter.open"),
        (Self::Done, "tasks.filter.done"),
    ];

    fn includes(self, done: bool) -> bool {
        match self {
            Self::All => true,
            Self::Open => !done,
            Self::Done => done,
        }
    }
}

pub(super) struct TaskPanel {
    extension: Extension,
    model: Entity<TaskList>,
    input: Entity<TextInput>,
    input_label: SharedString,
    filter: Filter,
    revision: u64,
    edited: bool,
    _subscriptions: [Subscription; 3],
}

impl TaskPanel {
    pub fn new(
        window: &mut Window,
        extension: Extension,
        model: Entity<TaskList>,
        cx: &mut Context<Self>,
    ) -> Self {
        let input_label = t(cx, "tasks.input.label");
        let input = cx.new(|cx| {
            TextInput::new(window, cx)
                .label(input_label.clone())
                .placeholder(input_label.clone())
        });
        let input_events =
            cx.subscribe_in(
                &input,
                window,
                |panel, input, event, window, cx| match event {
                    TextInputEvent::Changed => {
                        tracing::trace!("task draft changed");
                        panel.revision += 1;
                        let edited = !input.read(cx).text().is_empty();
                        if panel.edited != edited {
                            panel.edited = edited;
                            panel.extension.set_window_edited(window, edited, cx);
                        }
                        cx.notify();
                    }
                    TextInputEvent::Confirmed => panel.add(cx),
                },
            );
        let model_changes = cx.observe(&model, |_, _, cx| cx.notify());
        let panel = cx.weak_entity();
        let settings_changes = yard_settings::observe::<TaskSettings>(cx, move |cx| {
            let _ = panel.update(cx, |_, cx| cx.notify());
        });
        Self {
            extension,
            model,
            input,
            input_label,
            filter: Filter::default(),
            revision: 0,
            edited: false,
            _subscriptions: [input_events, model_changes, settings_changes],
        }
    }

    pub fn revision(&self, _: &App) -> u64 {
        self.revision
    }

    fn draft_revision(&self, cx: &App) -> Option<u64> {
        (!self.input.read(cx).text().is_empty()).then_some(self.revision)
    }

    pub fn close_request(
        &mut self,
        intent: CloseIntent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> CloseDecision {
        let draft = self.draft_revision(cx);
        let failures = (intent == CloseIntent::Quit || cx.windows().len() == 1)
            .then(|| self.model.read(cx).failures());
        let model = self.model.clone();
        let panel = cx.weak_entity();
        let wait = move |cx: &mut App| {
            let failures = failures?;
            model.update(cx, |model, cx| {
                model.wait_for_writes(
                    failures,
                    move |cx| {
                        let current = panel
                            .upgrade()
                            .and_then(|panel| panel.read(cx).draft_revision(cx));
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
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        let draft = self.input.read(cx).text().to_owned();
        let title = draft.trim();
        if title.is_empty() {
            tracing::trace!("empty task title refused");
            return;
        }
        let change = Change::Add(title.to_owned());
        self.input.update(cx, |input, cx| input.set_text("", cx));
        let panel = cx.weak_entity();
        self.model.update(cx, |model, cx| {
            model.write(
                change,
                move |saved, cx| {
                    if saved {
                        return;
                    }
                    let _ = panel.update(cx, |panel, cx| {
                        if panel.input.read(cx).text().is_empty() {
                            panel
                                .input
                                .update(cx, |input, cx| input.set_text(draft, cx));
                        }
                    });
                },
                cx,
            );
        });
    }

    fn row(&self, item: &Item, index: usize, cx: &Context<Self>) -> impl IntoElement {
        let id = item.id;
        let state = if item.done {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        };
        let toggle_model = self.model.clone();
        let delete_model = self.model.clone();
        let delete_tip = t(cx, "tasks.delete");
        let delete_name = t_with(cx, "tasks.delete_named", &[("title", &item.title)]);
        div().debug_selector(|| format!("tasks-row-{index}")).child(
            ListItem::new(("task", id as usize))
                .selectable(false)
                .aria_role(Role::ListItem)
                .child(
                    div()
                        .debug_selector(|| format!("tasks-toggle-{index}"))
                        .child(CardScroll::focus_target(
                            Checkbox::new(("task-toggle", id as usize), item.title.clone(), state)
                                .on_change(move |_, _, cx| {
                                    toggle_model.update(cx, |model, cx| {
                                        model.write(Change::Toggle(id), |_, _| {}, cx);
                                    });
                                }),
                        )),
                )
                .end_slot(
                    div()
                        .debug_selector(|| format!("tasks-delete-{index}"))
                        .child(CardScroll::focus_target(
                            IconButton::new(("task-delete", id as usize), IconName::Trash)
                                .style(ButtonStyle::Transparent)
                                .aria_label(delete_name)
                                .tooltip(Tooltip::text(delete_tip))
                                .on_click(move |_, cx| {
                                    delete_model.update(cx, |model, cx| {
                                        model.write(Change::Delete(id), |_, _| {}, cx);
                                    });
                                }),
                        )),
                ),
        )
    }
}

impl Render for TaskPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering task list");
        let label = t(cx, "tasks.input.label");
        if self.input_label != label {
            self.input_label = label.clone();
            self.input.update(cx, |input, cx| {
                input.set_label(label.clone(), cx);
                input.set_placeholder(label.clone(), cx);
            });
        }
        let input = self.input.read(cx);
        let focused = input.focus_handle(cx).is_focused(window);
        let model = self.model.read(cx);
        let add = div()
            .self_start()
            .debug_selector(|| "tasks-add".into())
            .child(CardScroll::focus_target(
                Button::new("tasks-add", t(cx, "tasks.add"))
                    .style(ButtonStyle::Filled)
                    .on_click({
                        let panel = cx.weak_entity();
                        move |_, cx| {
                            let _ = panel.update(cx, |panel, cx| panel.add(cx));
                        }
                    }),
            ));
        let clear_done =
            div()
                .debug_selector(|| "tasks-clear-done".into())
                .child(CardScroll::focus_target(
                    Button::new("tasks-clear-done", t(cx, "tasks.clear_done"))
                        .disabled(model.done_count() == 0)
                        .on_click({
                            let model = self.model.clone();
                            move |_, cx| {
                                model.update(cx, |model, cx| {
                                    model.write(Change::ClearDone, |_, _| {}, cx)
                                });
                            }
                        }),
                ));
        let filter_label = t(cx, "tasks.filter.label");
        let filter = Dropdown::new(
            "tasks-filter",
            filter_label.clone(),
            Filter::OPTIONS.iter().map(|(_, key)| t(cx, key)).collect(),
            Some(self.filter as usize),
        )
        .on_select({
            let panel = cx.weak_entity();
            move |index, _, cx| {
                let _ = panel.update(cx, |panel, cx| {
                    panel.filter = Filter::OPTIONS[index].0;
                    cx.notify();
                });
            }
        });
        let show_done = yard_settings::get::<TaskSettings>(cx).show_done;
        let rows = model
            .items
            .iter()
            .filter(|item| (show_done || !item.done) && self.filter.includes(item.done))
            .enumerate()
            .map(|(index, item)| self.row(item, index, cx));

        Card::new()
            .child(Headline::new(t(cx, "tasks.title")).size(HeadlineSize::Small))
            .child(
                v_flex()
                    .gap(Space::S4.rems(cx))
                    .child(Label::new(label))
                    .child(CardScroll::focus_target(
                        TextField::frame(focused, cx)
                            .debug_selector(|| "tasks-input".into())
                            .child(self.input.clone()),
                    ))
                    .child(add),
            )
            .children(model.status.map(|key| {
                div().debug_selector(|| "tasks-status".into()).child(
                    Callout::new("task-write-status", Severity::Error, t(cx, key))
                        .announce_urgently(),
                )
            }))
            .child(
                Toolbar::new("task-actions").aria_label(filter_label).child(
                    ActionRow::new()
                        .child(CardScroll::focus_target(filter))
                        .child(clear_done),
                ),
            )
            .child(
                List::new()
                    .id("task-items")
                    .empty_message(t(cx, "tasks.empty"))
                    .children(rows),
            )
    }
}
