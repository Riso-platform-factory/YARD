use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fmt,
    hash::Hash,
    rc::Rc,
};

use gpui::{
    Along, AnyElement, App, Axis, Context, CursorStyle, DispatchPhase, Div, ElementId,
    EventEmitter, InteractiveElement, IntoElement, ListSizingBehavior, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Overflow, ParentElement, Pixels, Render, ScrollEvent,
    ScrollHandle, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled,
    UniformListScrollHandle, Window, canvas, div, uniform_list,
};
use ui::{FluentBuilder, ScrollAxes, Scrollbars, WithScrollbar};

use crate::{Label, Space, TextColor, color, h_flex, v_flex};

type Accessor<Row, V> = dyn Fn(&Row) -> &V;
type Formatter<V> = dyn Fn(&V) -> SharedString;
type Comparator<V> = dyn Fn(&V, &V) -> Ordering;
type CellRenderer<V> = dyn Fn(&V, &mut Window, &mut App) -> AnyElement;

#[derive(Clone, Copy)]
struct ColumnWidth {
    step: Space,
    initial: f32,
    minimum: f32,
}

impl ColumnWidth {
    fn is_valid(self) -> bool {
        self.minimum.is_finite()
            && self.minimum > 0.
            && self.initial.is_finite()
            && self.initial >= self.minimum
    }
}

/// A column that reads and presents a typed value from a row.
pub struct Column<Row, V> {
    id: SharedString,
    title: SharedString,
    accessor: Rc<Accessor<Row, V>>,
    formatter: Option<Rc<Formatter<V>>>,
    comparator: Option<Rc<Comparator<V>>>,
    renderer: Option<Rc<CellRenderer<V>>>,
    width: ColumnWidth,
    resizable: bool,
}

impl<Row: 'static, V: 'static> Column<Row, V> {
    pub fn new(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        accessor: impl Fn(&Row) -> &V + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            accessor: Rc::new(accessor),
            formatter: None,
            comparator: None,
            renderer: None,
            width: ColumnWidth {
                step: Space::S48,
                initial: 3.,
                minimum: 1.,
            },
            resizable: true,
        }
    }

    pub fn formatter(mut self, formatter: impl Fn(&V) -> SharedString + 'static) -> Self {
        self.formatter = Some(Rc::new(formatter));
        self
    }

    pub fn comparator(mut self, comparator: impl Fn(&V, &V) -> Ordering + 'static) -> Self {
        self.comparator = Some(Rc::new(comparator));
        self
    }

    pub fn renderer(
        mut self,
        renderer: impl Fn(&V, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.renderer = Some(Rc::new(renderer));
        self
    }

    /// Sets the initial and minimum widths as multiples of the spacing step.
    pub fn width(mut self, step: Space, initial: f32, minimum: f32) -> Self {
        self.width = ColumnWidth {
            step,
            initial,
            minimum,
        };
        self
    }

    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Erases the value type so columns with different value types can share a schema.
    pub fn erase(self) -> TableColumn<Row> {
        let formatter = self.formatter.map(|formatter| {
            let accessor = self.accessor.clone();
            Box::new(move |row: &Row| formatter(accessor(row))) as Box<Formatter<Row>>
        });
        let comparator = self.comparator.map(|compare| {
            let accessor = self.accessor.clone();
            Box::new(move |left: &Row, right: &Row| compare(accessor(left), accessor(right)))
                as Box<Comparator<Row>>
        });
        let renderer = self.renderer.map(|render| {
            let accessor = self.accessor;
            Box::new(move |row: &Row, window: &mut Window, cx: &mut App| {
                render(accessor(row), window, cx)
            }) as Box<CellRenderer<Row>>
        });
        TableColumn {
            id: self.id,
            title: self.title,
            formatter,
            comparator,
            renderer,
            width: self.width,
            resizable: self.resizable,
        }
    }
}

/// A column in a heterogeneous table schema.
pub struct TableColumn<Row> {
    id: SharedString,
    title: SharedString,
    formatter: Option<Box<Formatter<Row>>>,
    comparator: Option<Box<Comparator<Row>>>,
    renderer: Option<Box<CellRenderer<Row>>>,
    width: ColumnWidth,
    resizable: bool,
}

impl<Row> TableColumn<Row> {
    pub fn format(&self, row: &Row) -> Option<SharedString> {
        self.formatter.as_ref().map(|format| format(row))
    }

    pub fn compare(&self, left: &Row, right: &Row) -> Option<Ordering> {
        self.comparator.as_ref().map(|compare| compare(left, right))
    }

    fn render_cell(&self, row: &Row, window: &mut Window, cx: &mut App) -> AnyElement {
        if let Some(render) = &self.renderer {
            render(row, window, cx)
        } else {
            Label::new(self.format(row).expect("validated table formatter"))
                .truncate()
                .into_any_element()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionMode {
    Single,
    Multiple,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableSortDirection {
    Ascending,
    Descending,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableSortChanged {
    pub column_id: SharedString,
    pub direction: Option<TableSortDirection>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableColumnWidthChanged {
    pub column_id: SharedString,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataTableError {
    NoColumns,
    DuplicateColumnId,
    InvalidColumnWidth,
    MissingFormatter,
    DuplicateRowId,
}

impl fmt::Display for DataTableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoColumns => "a table needs at least one column",
            Self::DuplicateColumnId => "table column IDs must be unique",
            Self::InvalidColumnWidth => {
                "table widths require a finite initial width at or above a positive, finite minimum"
            }
            Self::MissingFormatter => "every table column needs a plain-text formatter",
            Self::DuplicateRowId => "table row IDs must be unique",
        })
    }
}

impl std::error::Error for DataTableError {}

struct ColumnResize {
    column_id: SharedString,
    schema_revision: usize,
    start_x: Pixels,
    start_width: f32,
    preview_width: f32,
}

/// An entity-backed table with a fixed-height, virtualized body.
pub struct DataTable<Row, RowId> {
    id: SharedString,
    name: SharedString,
    rows: Rc<[Row]>,
    row_id: Box<dyn Fn(&Row) -> RowId>,
    row_ids: Vec<RowId>,
    row_element_ids: Rc<[usize]>,
    next_row_element_id: usize,
    display_order: Rc<[usize]>,
    columns: Rc<[TableColumn<Row>]>,
    column_ids: Vec<SharedString>,
    selection_mode: SelectionMode,
    // TODO(data-table): Set the active cell and selected IDs through the Part B interaction.
    active_cell: Option<(Option<RowId>, SharedString)>,
    selected_rows: HashSet<RowId>,
    widths: HashMap<SharedString, f32>,
    schema_revision: usize,
    resize: Option<ColumnResize>,
    horizontal_scroll: ScrollHandle,
    vertical_scroll: UniformListScrollHandle,
    empty_text: SharedString,
}

impl<Row: 'static, RowId: Eq + Hash + 'static> DataTable<Row, RowId> {
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        rows: Vec<Row>,
        row_id: impl Fn(&Row) -> RowId + 'static,
        columns: Vec<TableColumn<Row>>,
        selection_mode: SelectionMode,
        _: &mut Context<Self>,
    ) -> Result<Self, DataTableError> {
        let _group =
            tracing::info_span!("table-set-rows", rows = rows.len(), columns = columns.len())
                .entered();
        let column_ids = validate_columns(&columns).map_err(snapshot_refused)?;
        let row_ids = validate_rows(&rows, &row_id).map_err(snapshot_refused)?;
        let display_order: Rc<[usize]> = (0..rows.len()).collect();
        let table = Self {
            id: id.into(),
            name: name.into(),
            rows: rows.into(),
            row_id: Box::new(row_id),
            row_ids,
            row_element_ids: display_order.clone(),
            next_row_element_id: display_order.len(),
            display_order,
            columns: columns.into(),
            column_ids,
            selection_mode,
            active_cell: None,
            selected_rows: HashSet::new(),
            widths: HashMap::new(),
            schema_revision: 0,
            resize: None,
            horizontal_scroll: ScrollHandle::new(),
            vertical_scroll: UniformListScrollHandle::new(),
            empty_text: "Nothing to show".into(),
        };
        tracing::debug!("created table snapshot");
        Ok(table)
    }

    pub fn name(&self) -> &SharedString {
        &self.name
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn row_id_at(&self, display_index: usize) -> Option<&RowId> {
        self.display_order
            .get(display_index)
            .map(|&index| &self.row_ids[index])
    }

    pub fn column_ids(&self) -> &[SharedString] {
        &self.column_ids
    }

    /// Returns the committed width in multiples of the column's spacing step.
    pub fn column_width(&self, id: &SharedString) -> Option<f32> {
        self.columns
            .iter()
            .find(|column| &column.id == id)
            .map(|column| self.committed_width(column))
    }

    pub fn selection_mode(&self) -> SelectionMode {
        self.selection_mode
    }

    pub fn active_cell(&self) -> Option<&(Option<RowId>, SharedString)> {
        self.active_cell.as_ref()
    }

    pub fn selected_rows(&self) -> &HashSet<RowId> {
        &self.selected_rows
    }

    pub fn set_rows(
        &mut self,
        rows: Vec<Row>,
        cx: &mut Context<Self>,
    ) -> Result<(), DataTableError> {
        let _group = tracing::info_span!(
            "table-set-rows",
            rows = rows.len(),
            columns = self.columns.len()
        )
        .entered();
        let row_ids = validate_rows(&rows, &*self.row_id).map_err(snapshot_refused)?;
        self.replace_rows(rows, row_ids, cx);
        Ok(())
    }

    pub fn set_snapshot(
        &mut self,
        rows: Vec<Row>,
        columns: Vec<TableColumn<Row>>,
        cx: &mut Context<Self>,
    ) -> Result<(), DataTableError> {
        let _group =
            tracing::info_span!("table-set-rows", rows = rows.len(), columns = columns.len())
                .entered();
        let column_ids = validate_columns(&columns).map_err(snapshot_refused)?;
        let row_ids = validate_rows(&rows, &*self.row_id).map_err(snapshot_refused)?;

        self.widths.retain(|id, _| column_ids.contains(id));
        self.schema_revision = self.schema_revision.wrapping_add(1);
        self.resize = None;
        self.columns = columns.into();
        self.column_ids = column_ids;
        self.replace_rows(rows, row_ids, cx);
        Ok(())
    }

    fn replace_rows(&mut self, rows: Vec<Row>, row_ids: Vec<RowId>, cx: &mut Context<Self>) {
        // Retain GPUI element identity for surviving rows, even if the snapshot reorders them.
        let previous_ids: HashMap<_, _> = self
            .row_ids
            .iter()
            .zip(self.row_element_ids.iter().copied())
            .collect();
        self.row_element_ids = row_ids
            .iter()
            .map(|id| {
                previous_ids.get(id).copied().unwrap_or_else(|| {
                    let id = self.next_row_element_id;
                    self.next_row_element_id += 1;
                    id
                })
            })
            .collect();
        {
            let mut scroll = self.vertical_scroll.0.borrow_mut();
            if rows.is_empty() {
                scroll.base_handle.set_offset(Default::default());
                scroll.deferred_scroll_to_item = None;
            } else if let Some(request) = &mut scroll.deferred_scroll_to_item {
                request.item_index = request.item_index.min(rows.len() - 1);
            }
        }
        self.display_order = (0..rows.len()).collect();
        self.rows = rows.into();
        self.row_ids = row_ids;
        tracing::debug!("applied table snapshot");
        cx.notify();
    }

    pub fn set_empty_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.empty_text = text.into();
        cx.notify();
    }

    pub fn scroll_to_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.rows.len() {
            self.vertical_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn committed_width(&self, column: &TableColumn<Row>) -> f32 {
        self.widths
            .get(&column.id)
            .map_or(column.width.initial, |width| {
                width.max(column.width.minimum)
            })
    }

    fn width_factor(&self, column: &TableColumn<Row>) -> f32 {
        if let Some(resize) = &self.resize
            && resize.column_id == column.id
        {
            return resize.preview_width;
        }
        self.committed_width(column)
    }

    fn resizable_column(&self, id: &SharedString, schema_revision: usize) -> Option<usize> {
        if schema_revision != self.schema_revision {
            return None;
        }
        self.columns
            .iter()
            .position(|column| &column.id == id && column.resizable)
    }

    fn begin_resize(
        &mut self,
        column_id: &SharedString,
        schema_revision: usize,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let Some(column) = self.resizable_column(column_id, schema_revision) else {
            return;
        };
        self.resize = None;
        if event.click_count == 2 {
            self.commit_width(column, None, "reset", cx);
        } else {
            let start_width = self.committed_width(&self.columns[column]);
            self.resize = Some(ColumnResize {
                column_id: column_id.clone(),
                schema_revision,
                start_x: event.position.x,
                start_width,
                preview_width: start_width,
            });
        }
    }

    fn preview_resize(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(resize) = &self.resize
            && event.pressed_button == Some(MouseButton::Left)
            && let Some(column) = self.resizable_column(&resize.column_id, resize.schema_revision)
        {
            let width = self.columns[column].width;
            let delta = (event.position.x - resize.start_x) / width.step.px(window, cx);
            let preview = (resize.start_width + delta).max(width.minimum);
            if let Some(resize) = &mut self.resize
                && preview != resize.preview_width
            {
                tracing::trace!(column, "previewing column width");
                resize.preview_width = preview;
                cx.notify();
            }
        }
    }

    fn finish_resize(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left
            && let Some(resize) = self.resize.take()
            && resize.preview_width != resize.start_width
            && let Some(column) = self.resizable_column(&resize.column_id, resize.schema_revision)
        {
            self.commit_width(column, Some(resize.preview_width), "drag", cx);
        }
    }

    fn commit_width(
        &mut self,
        column: usize,
        width: Option<f32>,
        via: &'static str,
        cx: &mut Context<Self>,
    ) {
        let _group = tracing::info_span!("table-resize", column, via).entered();
        let column_id = self.column_ids[column].clone();
        if let Some(width) = width {
            self.widths.insert(column_id.clone(), width);
        } else {
            self.widths.remove(&column_id);
        }
        tracing::debug!("applied column width");
        cx.emit(TableColumnWidthChanged { column_id });
        cx.notify();
    }

    fn scroll_wheel(&self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        let axis = if delta.x.abs() > delta.y.abs() {
            Axis::Horizontal
        } else {
            Axis::Vertical
        };

        let vertical_scroll;
        let handle = match axis {
            Axis::Horizontal => &self.horizontal_scroll,
            Axis::Vertical if self.rows.is_empty() => return,
            Axis::Vertical => {
                vertical_scroll = self.vertical_scroll.0.borrow();
                &vertical_scroll.base_handle
            }
        };
        let offset = handle.offset();
        let next = offset.apply_along(axis, |current| {
            (current + delta.along(axis)).clamp(-handle.max_offset().along(axis), Pixels::ZERO)
        });
        if next != offset {
            handle.set_offset(next);
            cx.notify();
            cx.stop_propagation();
        }
    }

    fn render_header(
        &self,
        widths: &[Pixels],
        height: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let id = self.id.clone();
        let border = color("border_variant", cx);
        let padding = Space::S4.px(window, cx);
        let divider_width = Space::S8.px(window, cx);
        let title_inset = Space::S12.px(window, cx);
        h_flex()
            .debug_selector(move || format!("{id}/header"))
            .w_full()
            .h(height)
            .flex_none()
            .border_b_1()
            .when_some(border, |header, border| header.border_color(border))
            .children(self.columns.iter().zip(widths).map(|(column, &width)| {
                let column_id = column.id.clone();
                let schema_revision = self.schema_revision;
                let selector = format!("{}/header/{}", self.id, column.id);
                let divider_id = SharedString::from(format!("{}/divider/{}", self.id, column.id));
                let padding = padding.min(width / 2.);
                h_flex()
                    .id((ElementId::from(column.id.clone()), "header"))
                    .debug_selector(move || selector)
                    .relative()
                    .flex_none()
                    .w(width)
                    .h_full()
                    .overflow_hidden()
                    .items_center()
                    .px(padding)
                    .when(column.resizable, |cell| {
                        cell.pr(title_inset.min(width - padding))
                    })
                    .child(
                        Label::caption(column.title.clone())
                            .color(TextColor::Muted)
                            .truncate(),
                    )
                    .when(column.resizable, |cell| {
                        cell.child(
                            h_flex()
                                .id(divider_id.clone())
                                .debug_selector(move || divider_id.to_string())
                                .absolute()
                                .right_0()
                                .top_0()
                                .bottom_0()
                                .w(divider_width.min(width))
                                .items_center()
                                .justify_center()
                                .cursor(CursorStyle::ResizeLeftRight)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |table, event, _, cx| {
                                        table.begin_resize(&column_id, schema_revision, event, cx);
                                    }),
                                )
                                .child(
                                    div()
                                        .h(title_inset)
                                        .border_l_1()
                                        .when_some(border, |line, border| {
                                            line.border_color(border)
                                        }),
                                ),
                        )
                    })
            }))
    }
}

impl<Row: 'static, RowId: 'static> EventEmitter<TableSortChanged> for DataTable<Row, RowId> {}
impl<Row: 'static, RowId: 'static> EventEmitter<TableColumnWidthChanged> for DataTable<Row, RowId> {}

impl<Row: 'static, RowId: Eq + Hash + 'static> Render for DataTable<Row, RowId> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row_height = Space::S24.px(window, cx);
        let widths: Vec<_> = self
            .columns
            .iter()
            .map(|column| column.width.step.px(window, cx) * self.width_factor(column))
            .collect();
        let strip_width: Pixels = widths.iter().copied().sum();
        let table_id = self.id.clone();
        let list_id = ElementId::from((ElementId::from(self.id.clone()), "rows"));
        let row_index_to_input = self.display_order.clone();
        let row_element_ids = self.row_element_ids.clone();
        let rows = self.rows.clone();
        let columns = self.columns.clone();
        let header = self.render_header(&widths, row_height, window, cx);

        let body = if rows.is_empty() {
            div().flex_1().min_h_0().into_any_element()
        } else {
            let mut list = uniform_list(list_id, rows.len(), move |range, window, cx| {
                tracing::trace!(
                    first = range.start,
                    count = range.len(),
                    "building table rows"
                );
                let padding = Space::S4.px(window, cx);
                let hover = color("ghost_element_hover", cx);
                range
                    .map(|index| {
                        let input_index = row_index_to_input[index];
                        let row = &rows[input_index];
                        let row_selector = format!("{table_id}/row/{index}");
                        h_flex()
                            .id(row_element_ids[input_index])
                            .debug_selector(move || row_selector)
                            .w_full()
                            .h(row_height)
                            .when_some(hover, |row, hover| row.hover(move |style| style.bg(hover)))
                            .children(columns.iter().zip(&widths).map(|(column, &width)| {
                                let selector = format!("{table_id}/cell/{index}/{}", column.id);
                                h_flex()
                                    .id(column.id.clone())
                                    .debug_selector(move || selector)
                                    .flex_none()
                                    .w(width)
                                    .h_full()
                                    .overflow_hidden()
                                    .items_center()
                                    .px(padding.min(width / 2.))
                                    .child(column.render_cell(row, window, cx))
                            }))
                            .into_any_element()
                    })
                    .collect()
            });
            // Retain the list's tracked offset while routing wheel input at the table viewport.
            list.style().overflow.y = Some(Overflow::Hidden);
            list.with_sizing_behavior(ListSizingBehavior::Auto)
                .track_scroll(&self.vertical_scroll)
                .flex_1()
                .min_h_0()
                .w_full()
                .into_any_element()
        };

        let strip = v_flex()
            .w(strip_width)
            .min_w_full()
            .h_full()
            .flex_none()
            .child(header)
            .child(body);
        let horizontal_viewport = div()
            .id((ElementId::from(self.id.clone()), "horizontal-viewport"))
            .size_full()
            .overflow_hidden()
            .track_scroll(&self.horizontal_scroll)
            .child(strip);

        // The body overlay follows the viewport bounds while the content strip scrolls.
        let id = self.id.clone();
        let body_overlay = div()
            .absolute()
            .top(row_height)
            .bottom_0()
            .left_0()
            .right_0()
            .debug_selector(move || format!("{id}/body"));
        let body_overlay = if self.rows.is_empty() {
            let id = self.id.clone();
            body_overlay
                .child(
                    div()
                        .debug_selector(move || format!("{id}/empty"))
                        .p(Space::S8.px(window, cx))
                        .child(
                            Label::caption(self.empty_text.clone())
                                .color(TextColor::Muted)
                                .truncate(),
                        ),
                )
                .into_any_element()
        } else {
            body_overlay
                .custom_scrollbars(
                    Scrollbars::new(ScrollAxes::Vertical)
                        .id((ElementId::from(self.id.clone()), "vertical-scrollbar"))
                        .tracked_scroll_handle(&self.vertical_scroll)
                        .notify_content(),
                    window,
                    cx,
                )
                .into_any_element()
        };

        let preview = cx.listener(Self::preview_resize);
        let finish = cx.listener(|table, event, _, cx| table.finish_resize(event, cx));
        div()
            .id(self.id.clone())
            .relative()
            .size_full()
            .overflow_hidden()
            .on_scroll(
                cx.listener(|table, event, window, cx| table.scroll_wheel(event, window, cx)),
            )
            .child(horizontal_viewport)
            .child(body_overlay)
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        // Continue a divider gesture even when the pointer leaves the table.
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                preview(event, window, cx);
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                finish(event, window, cx);
                            }
                        });
                    },
                )
                .absolute(),
            )
            .custom_scrollbars(
                Scrollbars::new(ScrollAxes::Horizontal)
                    .id((ElementId::from(self.id.clone()), "horizontal-scrollbar"))
                    .tracked_scroll_handle(&self.horizontal_scroll)
                    .notify_content(),
                window,
                cx,
            )
    }
}

fn validate_columns<Row>(
    columns: &[TableColumn<Row>],
) -> Result<Vec<SharedString>, DataTableError> {
    if columns.is_empty() {
        return Err(DataTableError::NoColumns);
    }
    let mut unique = HashSet::with_capacity(columns.len());
    for column in columns {
        if !unique.insert(&column.id) {
            return Err(DataTableError::DuplicateColumnId);
        }
        if !column.width.is_valid() {
            return Err(DataTableError::InvalidColumnWidth);
        }
        if column.formatter.is_none() {
            return Err(DataTableError::MissingFormatter);
        }
    }
    Ok(columns.iter().map(|column| column.id.clone()).collect())
}

fn validate_rows<Row, RowId: Eq + Hash>(
    rows: &[Row],
    row_id: &dyn Fn(&Row) -> RowId,
) -> Result<Vec<RowId>, DataTableError> {
    let ids: Vec<_> = rows.iter().map(row_id).collect();
    let unique: HashSet<_> = ids.iter().collect();
    if unique.len() != ids.len() {
        return Err(DataTableError::DuplicateRowId);
    }
    Ok(ids)
}

fn snapshot_refused(error: DataTableError) -> DataTableError {
    tracing::warn!(reason = %error, "refused table snapshot");
    log::warn!("refused table snapshot: {error}");
    error
}
