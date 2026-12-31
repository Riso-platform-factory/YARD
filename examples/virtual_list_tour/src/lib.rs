//! The virtual list and scroll area review tour.
//! VIRTUAL_LIST_TOUR=controls exercises controls inside message rows.

#![cfg(feature = "dev")]

use gpui::{
    AnyElement, App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollHandle, Styled, Subscription, Task, Window, div,
};
use std::{cell::RefCell, rc::Rc, time::Duration};
use tracing::Instrument;
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, Label, Reveal, ScrollArea,
    ScrollAxes, SectionHeader, Space, StatusLine, VirtualList, VirtualListRow, h_flex, palette,
    v_flex,
};

mod controls;

const VARIABLE: &str = "VIRTUAL_LIST_TOUR";
const LARGE_COUNT: usize = 100_000;

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register_with(
        cx,
        extension,
        "virtual_list_tour",
        "Virtual list",
        "VIRTUAL_LIST_TOUR",
        &["large", "chat", "scroll-area", "empty", "controls"],
        move |_selected_case, _window, cx| {
            let _extension = &owner;

            let case = std::ffi::OsString::from(_selected_case);
            let create = match case.to_str() {
                Some("controls") => Tour::controls,
                Some("large") => Tour::large,
                Some("chat") => Tour::chat,
                Some("scroll-area") => Tour::scroll_areas,
                Some("empty") => Tour::empty,
                _ => {
                    log::warn!("Unknown {VARIABLE} case {case:?}");
                    tracing::warn!(variable = VARIABLE, "unknown virtual list tour case");
                    return None;
                }
            };
            let _span = tracing::info_span!("virtual-list-tour-init").entered();
            let tour = cx.new(create);
            let stop = tour.downgrade();
            let resume = tour.downgrade();
            let streaming = Rc::new(std::cell::Cell::new(false));
            let restart_stream = streaming.clone();
            let view: gpui::AnyView = {
                cx.new(|_| CardScroll::new(tour).with_title(|_| "Virtual list".into()))
                    .into()
            };

            tracing::debug!("placed the virtual list tour card");
            Some(crate::tour_page::Content::kept(
                view,
                move |cx| {
                    let _ = stop.update(cx, |tour, _| {
                        if let Tour::Chat { stream, .. } = tour {
                            streaming.set(stream.take().is_some());
                        }
                    });
                },
                move |cx| {
                    if restart_stream.get() {
                        let _ = resume.update(cx, |tour, cx| tour.toggle_stream(cx));
                    }
                },
            ))
        },
    );
}

struct Sample {
    id: u64,
    extra_lines: usize,
}

struct Samples {
    rows: Vec<Sample>,
    next_id: u64,
}

impl Samples {
    fn new(count: usize) -> Self {
        Self {
            rows: (0..count as u64)
                .map(|id| Sample { id, extra_lines: 0 })
                .collect(),
            next_id: count as u64,
        }
    }

    fn insert(&mut self, at: usize, count: u64) {
        let ids = self.next_id..self.next_id + count;
        self.next_id = ids.end;
        self.rows
            .splice(at..at, ids.map(|id| Sample { id, extra_lines: 0 }));
    }
}

#[derive(Clone, Copy)]
enum SampleKind {
    Large,
    Chat,
    Small,
}

struct ListExample {
    id: &'static str,
    list: Entity<VirtualList>,
    samples: Rc<RefCell<Samples>>,
    _changes: Subscription,
}

impl ListExample {
    fn new(
        id: &'static str,
        name: &'static str,
        count: usize,
        kind: SampleKind,
        cx: &mut Context<Tour>,
    ) -> Self {
        let samples = Rc::new(RefCell::new(Samples::new(count)));
        let ids = samples.clone();
        let rows = samples.clone();
        let list = cx.new(|cx| {
            let mut list =
                VirtualList::new(
                    id,
                    name,
                    count,
                    move |index, _| ids.borrow().rows[index].id.into(),
                    move |index, _, _, cx| {
                        let rows = rows.borrow();
                        let row = &rows.rows[index];
                        let (title, lines) = match kind {
                            SampleKind::Large => {
                                (format!("Row {}", row.id), [1, 3, 24][row.id as usize % 3])
                            }
                            SampleKind::Chat => (
                                format!("Message {}", row.id),
                                [1, 2, 4][row.id as usize % 3],
                            ),
                            SampleKind::Small => ("The only row".to_owned(), 1),
                        };
                        VirtualListRow::new(
                            v_flex()
                                .px(Space::S8.rems(cx))
                                .py(Space::S4.rems(cx))
                                .child(Label::new(title.clone()))
                                .children((1..lines + row.extra_lines).map(|line| {
                                    Label::new(format!("Line {} of {title}", line + 1))
                                })),
                        )
                        .aria_label(title)
                    },
                    cx,
                );
            match kind {
                SampleKind::Large => list.set_estimated_item_height(Some((Space::S48, 3.)), cx),
                SampleKind::Chat => list.set_keep_at_bottom(true, cx),
                SampleKind::Small => list.set_empty_text("There are no rows", cx),
            }
            list
        });
        let changes = cx.observe(&list, |_, _, cx| cx.notify());
        Self {
            id,
            list,
            samples,
            _changes: changes,
        }
    }

    fn viewport(&self, height: gpui::Rems) -> gpui::Div {
        let id = self.id;
        div()
            .debug_selector(move || id.into())
            .w_full()
            .h(height)
            .child(self.list.clone())
    }

    fn prepend(&self, cx: &mut App) {
        const ADDED: u64 = 5;
        self.samples.borrow_mut().insert(0, ADDED);
        self.list.update(cx, |list, cx| {
            list.prepend_keeping_position(ADDED as usize, cx)
        });
    }

    fn append(&self, cx: &mut App) {
        let count = self.list.read(cx).count();
        self.samples.borrow_mut().insert(count, 1);
        self.list.update(cx, |list, cx| list.push(1, cx));
    }

    fn grow(&self, index: usize, cx: &mut App) {
        self.samples.borrow_mut().rows[index].extra_lines += 2;
        self.list
            .update(cx, |list, cx| list.remeasure_item(index, cx));
    }

    fn remove_active(&self, window: &mut Window, cx: &mut App) {
        if let Some(index) = self.list.read(cx).active_index() {
            self.samples.borrow_mut().rows.remove(index);
            self.list.update(cx, |list, cx| {
                list.splice(index..index + 1, 0, cx)
                    .expect("active row is in the list");
                if window.last_input_was_keyboard() {
                    list.focus_handle(cx).focus(window, cx);
                }
            });
        }
    }

    fn row_count_status(&self, cx: &App) -> String {
        match self.list.read(cx).count() {
            1 => "1 row".into(),
            count => format!("{count} rows"),
        }
    }
}

enum Tour {
    Controls(controls::ControlsExample),
    Large(ListExample),
    Chat {
        list: ListExample,
        stream: Option<Task<()>>,
    },
    ScrollAreas([ScrollHandle; 3]),
    Empty {
        empty: ListExample,
        one: ListExample,
    },
}

impl Tour {
    fn controls(cx: &mut Context<Self>) -> Self {
        Self::Controls(controls::ControlsExample::new(cx))
    }

    fn large(cx: &mut Context<Self>) -> Self {
        Self::Large(ListExample::new(
            "virtual-list-tour-large-list",
            "Large list",
            LARGE_COUNT,
            SampleKind::Large,
            cx,
        ))
    }

    fn chat(cx: &mut Context<Self>) -> Self {
        Self::Chat {
            list: ListExample::new(
                "virtual-list-tour-chat-list",
                "Messages",
                24,
                SampleKind::Chat,
                cx,
            ),
            stream: None,
        }
    }

    fn scroll_areas(_: &mut Context<Self>) -> Self {
        Self::ScrollAreas(std::array::from_fn(|_| ScrollHandle::new()))
    }

    fn empty(cx: &mut Context<Self>) -> Self {
        Self::Empty {
            empty: ListExample::new(
                "virtual-list-tour-empty-list",
                "Empty list",
                0,
                SampleKind::Small,
                cx,
            ),
            one: ListExample::new(
                "virtual-list-tour-one-list",
                "Single-row list",
                1,
                SampleKind::Small,
                cx,
            ),
        }
    }

    fn toggle_stream(&mut self, cx: &mut Context<Self>) {
        let Self::Chat { stream, .. } = self else {
            return;
        };
        if stream.take().is_none() {
            let span = tracing::info_span!("virtual-list-tour-stream");
            *stream = Some(cx.spawn(async move |tour, cx| {
                async move {
                    loop {
                        cx.background_executor().timer(Duration::from_secs(1)).await;
                        if tour
                            .update(cx, |tour, cx| {
                                if let Tour::Chat { list, .. } = tour {
                                    list.append(cx);
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                }
                .instrument(span)
                .await
            }));
        }
        cx.notify();
    }

    fn large_group(list: &ListExample, cx: &mut Context<Self>) -> AnyElement {
        let jumps = [
            ("virtual-list-tour-jump-first", "First", 0),
            ("virtual-list-tour-jump-middle", "Middle", LARGE_COUNT / 2),
            ("virtual-list-tour-jump-last", "Last", usize::MAX),
        ];
        let mut actions = ActionRow::new();
        for (id, title, target) in jumps {
            let list = list.list.clone();
            actions = actions.child(button(id, title, move |_, _, cx| {
                list.update(cx, |list, cx| {
                    list.set_active(Some(target), Reveal::Nearest, cx)
                });
            }));
        }
        let actions = actions
            .child(button(
                "virtual-list-tour-insert-above",
                "Insert above",
                cx.listener(|tour, _, _, cx| {
                    if let Tour::Large(list) = tour {
                        list.prepend(cx);
                    }
                }),
            ))
            .child(button(
                "virtual-list-tour-grow-row",
                "Grow row",
                cx.listener(|tour, _, _, cx| {
                    if let Tour::Large(list) = tour {
                        let view = list.list.read(cx);
                        if view.count() > 0 {
                            list.grow(view.visible_range().start.saturating_sub(1), cx);
                        }
                    }
                }),
            ))
            .child(button(
                "virtual-list-tour-remove-active",
                "Remove active",
                cx.listener(|tour, _, window, cx| {
                    if let Tour::Large(list) = tour {
                        list.remove_active(window, cx);
                    }
                }),
            ));
        let state = list.list.read(cx);
        let built = state.built_range();
        let active = state
            .active_index()
            .map_or("none".into(), |index| index.to_string());
        let tour = cx.entity_id();
        let entity = list.list.clone();
        let previous = built.clone();
        let viewport = list
            .viewport(Space::S48.rems(cx) * 5.)
            .on_children_prepainted(move |_, _, cx| {
                if entity.read(cx).built_range() != previous {
                    cx.defer(move |cx| cx.notify(tour));
                }
            });
        group(
            0,
            "Mixed row heights",
            viewport,
            Some(actions),
            format!(
                "{} rows · Active {active} · Built {}..{}",
                state.count(),
                built.start,
                built.end
            ),
            cx,
        )
    }

    fn chat_group(list: &ListExample, streaming: bool, cx: &mut Context<Self>) -> AnyElement {
        let actions = ActionRow::new()
            .child(button(
                "virtual-list-tour-chat-add",
                "Add message",
                cx.listener(|tour, _, _, cx| {
                    if let Tour::Chat { list, .. } = tour {
                        list.append(cx);
                    }
                }),
            ))
            .child(button(
                "virtual-list-tour-chat-grow",
                "Grow last",
                cx.listener(|tour, _, _, cx| {
                    if let Tour::Chat { list, .. } = tour {
                        list.grow(list.list.read(cx).count() - 1, cx);
                    }
                }),
            ))
            .child(button(
                "virtual-list-tour-chat-stream",
                if streaming { "Stop stream" } else { "Stream" },
                cx.listener(|tour, _, _, cx| tour.toggle_stream(cx)),
            ))
            .child(button(
                "virtual-list-tour-chat-load-older",
                "Load older",
                cx.listener(|tour, _, _, cx| {
                    if let Tour::Chat { list, .. } = tour {
                        list.prepend(cx);
                    }
                }),
            ));
        let state = list.list.read(cx);
        let follows = state.is_following_bottom();
        let count = state.count();
        let actions = if follows {
            actions
        } else {
            let list = list.list.clone();
            actions.child(button(
                "virtual-list-tour-chat-jump-bottom",
                "Jump to bottom",
                move |_, _, cx| {
                    list.update(cx, |list, cx| list.scroll_to_end(cx));
                },
            ))
        };
        group(
            0,
            "Messages",
            list.viewport(Space::S48.rems(cx) * 5.),
            Some(actions),
            format!(
                "{count} messages · Following {}",
                if follows { "on" } else { "paused" }
            ),
            cx,
        )
    }
}

fn button(
    id: &'static str,
    title: &'static str,
    click: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    CardScroll::focus_target(
        div()
            .debug_selector(move || id.into())
            .child(Button::new(id, title).on_click(move |window, cx| click(&(), window, cx))),
    )
}

fn group(
    index: usize,
    title: &'static str,
    content: impl IntoElement,
    actions: Option<ActionRow>,
    status: String,
    cx: &App,
) -> AnyElement {
    let id = format!("virtual-list-tour-group-{index}");
    let status_id = format!("{id}-status");
    let heading_id = [
        "virtual-list-tour-group-0-heading",
        "virtual-list-tour-group-1-heading",
        "virtual-list-tour-group-2-heading",
    ][index];
    CardScroll::reveal_group(
        v_flex()
            .debug_selector(move || id)
            .gap(Space::S8.rems(cx))
            .child(SectionHeader::new(title).debug_selector(heading_id))
            .child(CardScroll::focus_target(content))
            .children(actions)
            .child(
                div()
                    .debug_selector(move || status_id)
                    .child(StatusLine::new(status).id(("virtual-list-status", index))),
            ),
    )
    .into_any_element()
}

fn scroll_group(index: usize, handle: &ScrollHandle, cx: &Context<Tour>) -> AnyElement {
    let (id, title, axes, rows, columns) = [
        (
            "virtual-list-tour-scroll-both",
            "Two-axis scrolling",
            ScrollAxes::Both,
            14,
            12,
        ),
        (
            "virtual-list-tour-scroll-horizontal",
            "Horizontal scrolling",
            ScrollAxes::Horizontal,
            1,
            12,
        ),
        (
            "virtual-list-tour-scroll-fit",
            "Content fits",
            ScrollAxes::Both,
            1,
            2,
        ),
    ][index];
    let height = Space::S48.rems(cx) * if index == 0 { 3. } else { 1. };
    let offset = handle.offset();
    let max = handle.max_offset();
    let tour = cx.entity_id();
    let measured = handle.clone();
    let cell_width = Space::S48.rems(cx) * 2.;
    let cells = v_flex()
        .w(cell_width * columns as f32)
        .flex_none()
        .children((1..=rows).map(|row| {
            h_flex().children((1..=columns).map(|column| {
                div()
                    .w(cell_width)
                    .h(Space::S32.rems(cx))
                    .flex_none()
                    .border_b_1()
                    .border_r_1()
                    .border_color(palette(cx).border)
                    .p(Space::S4.rems(cx))
                    .child(Label::new(format!("{row}, {column}")))
            }))
        }));
    group(
        index,
        title,
        div()
            .debug_selector(move || id.into())
            .w_full()
            .h(height)
            .child(
                ScrollArea::new(id, handle)
                    .axes(axes)
                    .size_full()
                    .child(cells),
            )
            .on_children_prepainted(move |_, _, cx| {
                if measured.max_offset() != max || measured.offset() != offset {
                    cx.defer(move |cx| cx.notify(tour));
                }
            }),
        None,
        format!(
            "Offset ({:.0}, {:.0}) · Max ({:.0}, {:.0})",
            offset.x.to_f64().abs(),
            offset.y.to_f64().abs(),
            max.x.to_f64(),
            max.y.to_f64()
        ),
        cx,
    )
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let groups = match self {
            Self::Controls(example) => vec![example.render(cx)],
            Self::Large(list) => vec![Self::large_group(list, cx)],
            Self::Chat { list, stream } => vec![Self::chat_group(list, stream.is_some(), cx)],
            Self::ScrollAreas(handles) => handles
                .iter()
                .enumerate()
                .map(|(i, handle)| scroll_group(i, handle, cx))
                .collect(),
            Self::Empty { empty, one } => {
                let height = Space::S32.rems(cx);
                let actions = ActionRow::new().child(button(
                    "virtual-list-tour-empty-remove-active",
                    "Remove active",
                    cx.listener(|tour, _, window, cx| {
                        if let Tour::Empty { one, .. } = tour {
                            one.remove_active(window, cx);
                        }
                    }),
                ));
                vec![
                    group(
                        0,
                        "Empty list",
                        empty.viewport(height),
                        None,
                        empty.row_count_status(cx),
                        cx,
                    ),
                    group(
                        1,
                        "Single-row list",
                        one.viewport(height),
                        Some(actions),
                        one.row_count_status(cx),
                        cx,
                    ),
                ]
            }
        };
        Card::new()
            .id("virtual-list-tour-card")
            .debug_selector(|| "virtual-list-tour-card".into())
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "virtual-list-tour-title".into())
                    .child(Headline::new("Virtual list").size(HeadlineSize::Small)),
            )
            .children(groups)
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
