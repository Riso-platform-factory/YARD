use super::*;
use yard_ui::{IconButton, IconName, RadioGroup, Switch};

struct Row {
    id: u64,
    extra: usize,
    selected: Option<usize>,
    pinned: bool,
}

pub(super) struct ControlsExample {
    list: Entity<VirtualList>,
    rows: Rc<RefCell<Vec<Row>>>,
    last: Rc<RefCell<String>>,
    _changes: Subscription,
}

fn selector(id: u64, suffix: &str) -> String {
    format!("virtual-list-tour-controls-row-{id}-{suffix}")
}

impl ControlsExample {
    pub(super) fn new(cx: &mut Context<Tour>) -> Self {
        let rows = Rc::new(RefCell::new(
            (0..200)
                .map(|id| Row {
                    id,
                    extra: 0,
                    selected: None,
                    pinned: false,
                })
                .collect::<Vec<_>>(),
        ));
        let last = Rc::new(RefCell::new("No control used".to_owned()));
        let ids = rows.clone();
        let content = rows.clone();
        let last_action = last.clone();
        let tour = cx.entity_id();
        let list = cx.new(|cx| {
            VirtualList::new(
                "virtual-list-tour-controls-list",
                "Messages with controls",
                200,
                move |index, _| ids.borrow()[index].id.into(),
                move |index, _, _, cx| {
                    let data = content.borrow();
                    let row = &data[index];
                    let id = row.id;
                    let mut body = v_flex()
                        .items_start()
                        .debug_selector(move || format!("virtual-list-tour-controls-row-{id}"))
                        .gap(Space::S8.rems(cx))
                        .p(Space::S8.rems(cx))
                        .child(Label::new(format!("Row {id}")))
                        .children(
                            (0..id as usize % 3 + row.extra).map(|_| Label::new("Message details")),
                        );
                    let action = |name: &'static str| {
                        let last = last_action.clone();
                        move |window: &mut Window, cx: &mut App| {
                            *last.borrow_mut() = format!("Row {id}: {name}");
                            cx.notify(tour);
                            window.refresh();
                        }
                    };
                    if id.is_multiple_of(3) {
                        let rows = content.clone();
                        let report = action("Choose option");
                        let mut question = RadioGroup::new(selector(id, "question"), "Question")
                            .selected(row.selected);
                        for option in 0..3 {
                            question = question.option(
                                selector(id, &format!("option-{option}")),
                                format!("Option {}", option + 1),
                            );
                        }
                        body = body
                            .child(question.on_change(move |selected, window, cx| {
                                if let Some(row) =
                                    rows.borrow_mut().iter_mut().find(|row| row.id == id)
                                {
                                    row.selected = Some(selected);
                                }
                                report(window, cx);
                            }))
                            .child(
                                div().debug_selector(move || selector(id, "send")).child(
                                    Button::new(selector(id, "send"), "Send")
                                        .disabled(row.selected.is_none())
                                        .on_click(action("Send")),
                                ),
                            );
                    }
                    if id.is_multiple_of(5) {
                        let mut review = h_flex().gap(Space::S8.rems(cx));
                        for (suffix, label) in [
                            ("approve", "Approve"),
                            ("hold", "Hold"),
                            ("reject", "Reject"),
                        ] {
                            review = review.child(
                                div().debug_selector(move || selector(id, suffix)).child(
                                    Button::new(selector(id, suffix), label)
                                        .disabled(suffix == "reject" && id.is_multiple_of(2))
                                        .on_click(action(label)),
                                ),
                            );
                        }
                        body = body.child(review);
                    }
                    if id.is_multiple_of(7) {
                        let rows = content.clone();
                        let report = action("Pin");
                        body = body.child(
                            h_flex()
                                .gap(Space::S8.rems(cx))
                                .child(
                                    div()
                                        .debug_selector(move || selector(id, "evidence"))
                                        .child(
                                            IconButton::new(
                                                selector(id, "evidence"),
                                                IconName::Info,
                                            )
                                            .aria_label("Open evidence")
                                            .tooltip(yard_ui::Tooltip::text("Open evidence"))
                                            .on_click(action("Open evidence")),
                                        ),
                                )
                                .child(
                                    Switch::new(selector(id, "pin"), "Pin", row.pinned)
                                        .show_label(true)
                                        .on_toggle(move |pinned, window, cx| {
                                            if let Some(row) = rows
                                                .borrow_mut()
                                                .iter_mut()
                                                .find(|row| row.id == id)
                                            {
                                                row.pinned = pinned;
                                            }
                                            report(window, cx);
                                        }),
                                ),
                        );
                    }
                    VirtualListRow::new(body).aria_label(format!("Row {id}"))
                },
                cx,
            )
        });
        let changes = cx.observe(&list, |_, _, cx| cx.notify());
        Self {
            list,
            rows,
            last,
            _changes: changes,
        }
    }

    pub(super) fn render(&self, cx: &Context<Tour>) -> AnyElement {
        let mut actions = ActionRow::new();
        for (remove, id, title) in [
            (
                true,
                "virtual-list-tour-controls-remove-delayed",
                "Remove active row in 2 s",
            ),
            (
                false,
                "virtual-list-tour-controls-rebuild-delayed",
                "Rebuild active row in 2 s",
            ),
        ] {
            let list = self.list.clone();
            let rows = self.rows.clone();
            actions = actions.child(button(id, title, move |_, _, cx| {
                let list = list.clone();
                let rows = rows.clone();
                let span = tracing::info_span!("virtual-list-tour-delayed-change", remove);
                cx.spawn(async move |cx| {
                    async move {
                        cx.background_executor().timer(Duration::from_secs(2)).await;
                        list.update(cx, |list, cx| {
                            if let Some(index) = list.active_index() {
                                if remove {
                                    rows.borrow_mut().remove(index);
                                    list.splice(index..index + 1, 0, cx)
                                        .expect("active row exists");
                                } else {
                                    rows.borrow_mut()[index].extra += 3;
                                    list.remeasure_item(index, cx);
                                }
                            }
                        });
                    }
                    .instrument(span)
                    .await;
                })
                .detach();
            }));
        }
        let active = self
            .list
            .read(cx)
            .active_index()
            .map_or("none".to_owned(), |index| index.to_string());
        group(
            0,
            "Controls in messages",
            v_flex().gap(Space::S8.rems(cx)).child(actions).child(
                div()
                    .debug_selector(|| "virtual-list-tour-controls-list".into())
                    .w_full()
                    .h(Space::S48.rems(cx) * 7.)
                    .child(self.list.clone()),
            ),
            None,
            format!(
                "{} rows · Active {active} · {}",
                self.rows.borrow().len(),
                self.last.borrow()
            ),
            cx,
        )
    }
}
