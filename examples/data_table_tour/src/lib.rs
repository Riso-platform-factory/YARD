//! The data table review tour.

#![cfg(feature = "dev")]

use gpui::{
    AnyElement, App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    Render, Styled, Subscription, Window, div,
};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Column, DataTable, Headline, HeadlineSize, SectionHeader,
    SelectionMode, Space, StatusLine, TableColumn, TableRowActivated, TableRowActivation, v_flex,
};

const VARIABLE: &str = "DATA_TABLE_TOUR";
const COPY_TABLE: &str = "data-table-copy";
const INSERT_TOP: &str = "data-table-tour-insert-top";
const REPLACE_ROW: &str = "data-table-replace-row";

#[derive(Clone, Copy)]
enum Case {
    Wide,
    Selection,
    Copy,
    Empty,
}

pub fn init(cx: &mut App, extension: &Extension) {
    for (locale, catalog) in [
        ("en", include_str!("../locales/en.json")),
        ("vi", include_str!("../locales/vi.json")),
    ] {
        extension
            .register_strings(cx, locale, catalog)
            .expect("valid data table tour catalog");
    }
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "data_table_tour",
        "Data table",
        "DATA_TABLE_TOUR",
        &["wide", "selection", "copy", "empty"],
        move |_selected_case, _window, cx| {
            let _extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let case = match value.to_str() {
                Some("wide") => Case::Wide,
                Some("selection") => Case::Selection,
                Some("copy") => Case::Copy,
                Some("empty") => Case::Empty,
                _ => {
                    log::warn!("Unknown {VARIABLE} case {value:?}");
                    tracing::warn!("unknown data table tour case");
                    return None;
                }
            };
            let _group = tracing::info_span!("data-table-tour-init").entered();
            let view: gpui::AnyView = {
                let card = cx.new(|cx| Tour::new(case, cx));
                cx.new(|_| CardScroll::new(card).with_title(|_| "Data table".into()))
                    .into()
            };

            tracing::debug!("placed the data table tour card");
            Some(view)
        },
    );
}

#[derive(Clone)]
struct Row {
    id: u32,
    name: String,
    count: u32,
    ready: bool,
    daily_counts: [u32; 5],
}

impl Row {
    fn sample(id: u32, value: u32) -> Self {
        Self {
            id,
            name: format!("Record {value}"),
            count: value % 100,
            ready: value.is_multiple_of(2),
            daily_counts: [0, 1, 2, 3, 4].map(|day| (value + day * 23) % 100),
        }
    }
}

type Table = DataTable<Row, u32>;

fn name_column() -> Column<Row, String> {
    Column::new("name", "Name", |row: &Row| &row.name).formatter(|value| value.clone().into())
}

fn columns() -> Vec<TableColumn<Row>> {
    vec![
        name_column()
            .comparator(String::cmp)
            .width(Space::S48, 5., 2.)
            .erase(),
        Column::new("count", "Count", |row: &Row| &row.count)
            .formatter(|count| count.to_string().into())
            .comparator(u32::cmp)
            .width(Space::S48, 2., 1.)
            .erase(),
        Column::new("status", "Status", |row: &Row| &row.ready)
            .formatter(|ready| if *ready { "Ready" } else { "Pending" }.into())
            .comparator(bool::cmp)
            .width(Space::S48, 2., 1.)
            .erase(),
    ]
}

struct Group {
    heading: &'static str,
    table: Entity<Table>,
    opened: Option<TableRowActivated<u32>>,
    _activation: Option<Subscription>,
    _table_changes: Subscription,
}

impl Group {
    fn new(
        id: &'static str,
        heading: &'static str,
        rows: Vec<Row>,
        columns: Vec<TableColumn<Row>>,
        mode: SelectionMode,
        cx: &mut Context<Tour>,
    ) -> Self {
        let tour = cx.weak_entity();
        let table = cx.new(|cx| {
            let table = Table::new(id, heading, rows, |row| row.id, columns, mode, cx)
                .expect("valid tour fixture");
            if id != COPY_TABLE {
                return table;
            }
            table.with_row_menu(move |menu, target, _, cx| {
                let count = target.rows.len();
                let tour = tour.clone();
                menu.entry(
                    yard_i18n::t(cx, "data_table_tour.count_selected"),
                    move |_, cx| {
                        if let Some(tour) = tour.upgrade() {
                            tour.update(cx, |tour, cx| {
                                tour.counted = Some(count);
                                cx.notify();
                            });
                        }
                    },
                )
            })
        });
        let table_changes = cx.observe(&table, |_, _, cx| cx.notify());
        Self {
            heading,
            table,
            opened: None,
            _activation: None,
            _table_changes: table_changes,
        }
    }
}

struct Tour {
    case: Case,
    groups: Vec<Group>,
    counted: Option<usize>,
}

impl Tour {
    fn new(case: Case, cx: &mut Context<Self>) -> Self {
        use SelectionMode::{Multiple, Single};
        let groups = match case {
            Case::Wide => {
                let mut schema = columns();
                schema.extend(
                    [
                        ("mon", "Monday"),
                        ("tue", "Tuesday"),
                        ("wed", "Wednesday"),
                        ("thu", "Thursday"),
                        ("fri", "Friday"),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(day, (id, title))| {
                        Column::new(id, title, move |row: &Row| &row.daily_counts[day])
                            .formatter(|count| count.to_string().into())
                            .comparator(u32::cmp)
                            .erase()
                    }),
                );
                vec![Group::new(
                    "data-table-wide",
                    "Daily counts",
                    (0..100_000).map(|id| Row::sample(id, id)).collect(),
                    schema,
                    Multiple,
                    cx,
                )]
            }
            Case::Selection => {
                let rows = || (0..6).map(|id| Row::sample(id, id.max(1))).collect();
                let mut groups = vec![
                    Group::new(
                        "data-table-single",
                        "Single selection",
                        rows(),
                        columns(),
                        Single,
                        cx,
                    ),
                    Group::new(
                        "data-table-multiple",
                        "Multiple selection",
                        rows(),
                        columns(),
                        Multiple,
                        cx,
                    ),
                ];
                for group in &mut groups {
                    group._activation = Some(cx.subscribe(
                        &group.table,
                        |tour, table, event: &TableRowActivated<u32>, cx| {
                            if let Some(group) =
                                tour.groups.iter_mut().find(|group| group.table == table)
                            {
                                group.opened = Some(event.clone());
                                cx.notify();
                            }
                        },
                    ));
                }
                groups
            }
            Case::Copy => {
                let special_names = [
                    "Tabbed\tvalue",
                    "Line one\nLine two",
                    "\"Quoted\"",
                    "Tiếng Việt",
                ];
                let rows = (0..24)
                    .map(|id| {
                        let mut row = Row::sample(id, id);
                        if let Some(name) = special_names.get(id as usize) {
                            row.name = (*name).into();
                        }
                        row
                    })
                    .collect();
                vec![Group::new(
                    COPY_TABLE,
                    "Copy as TSV",
                    rows,
                    columns(),
                    Multiple,
                    cx,
                )]
            }
            Case::Empty => {
                let schema = || vec![name_column().resizable(false).erase()];
                vec![
                    Group::new(
                        "data-table-empty",
                        "Empty snapshot",
                        vec![],
                        schema(),
                        Single,
                        cx,
                    ),
                    Group::new(
                        "data-table-one",
                        "One row",
                        vec![Row::sample(0, 0)],
                        schema(),
                        Single,
                        cx,
                    ),
                ]
            }
        };
        Self {
            case,
            groups,
            counted: None,
        }
    }

    fn group(&self, index: usize, group: &Group, cx: &Context<Self>) -> impl IntoElement {
        let selector = format!("data-table-tour-group-{index}");
        let heading_selector = [
            "data-table-tour-group-0-heading",
            "data-table-tour-group-1-heading",
        ][index];
        let status_selector = format!("{selector}-status");
        let table = group.table.read(cx);
        let selected = table.selected_rows().len();
        let status = match (self.case, index) {
            (Case::Wide, _) => {
                let active = table.active_cell().and_then(|(id, _)| *id).map_or_else(
                    || yard_i18n::t(cx, "data_table_tour.header").to_string(),
                    |id| format!("Record {id}"),
                );
                yard_i18n::t_with(
                    cx,
                    "data_table_tour.wide_status",
                    &[
                        ("rows", &table.rows().len().to_string()),
                        ("selected", &selected.to_string()),
                        ("active", &active),
                    ],
                )
                .to_string()
            }
            (Case::Selection, _) => {
                let find_row = |id| table.rows().iter().find(|row| row.id == id);
                let active = table
                    .active_cell()
                    .and_then(|(id, _)| id.and_then(find_row));
                let mut status = yard_i18n::t_with(
                    cx,
                    "data_table_tour.selection_status",
                    &[("selected", &selected.to_string())],
                )
                .to_string();
                if let Some(row) = active {
                    let active =
                        yard_i18n::t_with(cx, "data_table_tour.active_row", &[("row", &row.name)]);
                    status = format!("{status} · {active}");
                }
                if let Some(event) = &group.opened
                    && let Some(row) = find_row(event.row_id)
                {
                    let key = match event.via {
                        TableRowActivation::Key => "data_table_tour.opened_key",
                        TableRowActivation::DoubleClick => "data_table_tour.opened_double_click",
                    };
                    let opened = yard_i18n::t_with(cx, key, &[("row", &row.name)]);
                    format!("{opened} · {status}")
                } else {
                    status
                }
            }
            (Case::Copy, _) => {
                let status = yard_i18n::t_with(
                    cx,
                    "data_table_tour.selection_status",
                    &[("selected", &selected.to_string())],
                );
                let message = match self.counted {
                    Some(count) => yard_i18n::t_with(
                        cx,
                        "data_table_tour.counted",
                        &[("count", &count.to_string())],
                    ),
                    None => yard_i18n::t(cx, "data_table_tour.copy_hint"),
                };
                format!("{status} · {message}")
            }
            (Case::Empty, 0) => "The header stays when the snapshot is empty.".into(),
            (Case::Empty, _) => format!("Current row: {}", table.rows()[0].name),
        };
        let height = match self.case {
            Case::Wide => Space::S48.rems(cx) * 6.,
            Case::Selection | Case::Copy => Space::S48.rems(cx) * 4.,
            Case::Empty => Space::S48.rems(cx) * 2.,
        };
        let action = match (self.case, index) {
            (Case::Wide, _) => Some((INSERT_TOP, yard_i18n::t(cx, "data_table_tour.insert_top"))),
            (Case::Empty, 1) => Some((REPLACE_ROW, "Replace row".into())),
            _ => None,
        }
        .map(|(id, label)| {
            let table = group.table.clone();
            let case = self.case;
            let button = Button::new(id, label).on_click(move |_, cx| {
                table.update(cx, |table, cx| {
                    let rows = if matches!(case, Case::Wide) {
                        let next = table.rows().len() as u32;
                        let mut rows = Vec::with_capacity(table.rows().len() + 1);
                        rows.push(Row::sample(next, next));
                        rows.extend_from_slice(table.rows());
                        rows
                    } else {
                        let next = table.rows()[0].id + 1;
                        vec![Row::sample(next, next)]
                    };
                    table.set_rows(rows, cx).expect("valid tour snapshot");
                });
            });
            ActionRow::new().child(
                div()
                    .debug_selector(move || id.into())
                    .child(CardScroll::focus_target(button)),
            )
        });
        CardScroll::reveal_group(
            v_flex()
                .debug_selector(move || selector)
                .gap(Space::S8.rems(cx))
                .child(SectionHeader::new(group.heading).debug_selector(heading_selector))
                .child(CardScroll::focus_target(
                    div().w_full().h(height).child(group.table.clone()),
                ))
                .children(action)
                .child(
                    div()
                        .debug_selector(move || status_selector)
                        .child(StatusLine::new(status).id(("data-table-status", index))),
                ),
        )
    }
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let groups: Vec<AnyElement> = self
            .groups
            .iter()
            .enumerate()
            .map(|(index, group)| self.group(index, group, cx).into_any_element())
            .collect();
        Card::new()
            .id("data-table-tour-card")
            .debug_selector(|| "data-table-tour-card".into())
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "data-table-tour-title".into())
                    .child(Headline::new("Data table").size(HeadlineSize::Small)),
            )
            .children(groups)
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
