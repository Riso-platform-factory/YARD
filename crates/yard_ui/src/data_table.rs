use std::{
    cell::Cell,
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fmt,
    hash::Hash,
    ops::Range,
    rc::Rc,
};

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase, Div, ElementId,
    EventEmitter, FocusHandle, Focusable, HoverListenerMode, InteractiveElement, IntoElement,
    ListSizingBehavior, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Overflow, ParentElement, Pixels, Render, Role, ScrollEvent, ScrollHandle, ScrollStrategy,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Subscription,
    UniformListScrollHandle, Window,
    accesskit::{Node, NodeId, SortDirection},
    canvas, div, point, size, uniform_list,
};
use ui::{FluentBuilder, WithScrollbar};

use crate::{
    Icon, IconName, IconSize, Label, Menu, Reveal, ScrollAxes, Space, TextColor, color, h_flex,
    menu::{AccessibleContextMenu, attach_context_menu},
    scroll::{UniformAnchor, scroll_wheel_step, scrollbars},
    theming::OpenContextMenu,
    v_flex,
};

gpui::actions!(
    yard_data_table,
    [SelectTableRow, SelectAllTableRows, ActivateTableCell]
);

#[derive(Clone, Debug, Default, gpui::Action, serde::Deserialize, schemars::JsonSchema)]
#[action(namespace = yard_data_table)]
struct CopyTableRows {
    #[serde(skip)]
    from_menu: bool,
}

impl PartialEq for CopyTableRows {
    fn eq(&self, _: &Self) -> bool {
        // Invocation metadata must not affect key binding lookup.
        true
    }
}

#[derive(
    Clone, Debug, Default, PartialEq, gpui::Action, serde::Deserialize, schemars::JsonSchema,
)]
#[action(namespace = yard_data_table)]
struct MoveTableCursor {
    movement: CursorMovement,
    #[serde(default)]
    extend: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
enum CursorMovement {
    #[default]
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    RowStart,
    RowEnd,
    FirstCell,
    LastCell,
}

pub(crate) fn bind_control_keys(cx: &mut App) {
    use CursorMovement::*;
    use yard_keymap::{BindingSource, BindingSpec};

    crate::dropdown::bind_keys(cx);
    let binding = |key, action: Box<dyn gpui::Action>| {
        BindingSpec::new(key, action, Some("YardDataTable"), BindingSource::Ui)
    };
    let mut movements = vec![
        ("up", Up, false),
        ("down", Down, false),
        ("left", Left, false),
        ("right", Right, false),
        ("shift-up", Up, true),
        ("shift-down", Down, true),
        ("shift-left", Left, false),
        ("shift-right", Right, false),
        ("pageup", PageUp, false),
        ("pagedown", PageDown, false),
        ("home", RowStart, false),
        ("end", RowEnd, false),
        ("ctrl-home", FirstCell, false),
        ("ctrl-end", LastCell, false),
    ];
    let select_all = if cfg!(target_os = "macos") {
        movements.extend([("cmd-up", FirstCell, false), ("cmd-down", LastCell, false)]);
        "cmd-a"
    } else {
        "ctrl-a"
    };
    let mut keys: Vec<_> = movements
        .into_iter()
        .map(|(key, movement, extend)| binding(key, Box::new(MoveTableCursor { movement, extend })))
        .collect();
    keys.extend([
        binding("space", Box::new(SelectTableRow)),
        binding("enter", Box::new(ActivateTableCell)),
        binding(select_all, Box::new(SelectAllTableRows)),
        binding(
            if cfg!(target_os = "macos") {
                "cmd-c"
            } else {
                "ctrl-c"
            },
            Box::<CopyTableRows>::default(),
        ),
    ]);
    yard_keymap::register_bindings(cx, keys);
}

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

    fn render_cell(
        &self,
        row: &Row,
        label: &SharedString,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        if let Some(render) = &self.renderer {
            render(row, window, cx)
        } else {
            Label::new(label.clone()).truncate().into_any_element()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionMode {
    Single,
    Multiple,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableSelectionGesture {
    Replace,
    Extend,
    Toggle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableSelectionChanged<RowId: Eq + Hash> {
    pub selected_ids: HashSet<RowId>,
    pub active_id: Option<RowId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableRowActivation {
    Key,
    DoubleClick,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableRowActivated<RowId> {
    pub row_id: RowId,
    pub column_id: SharedString,
    pub via: TableRowActivation,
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
    rows: Vec<Row>,
    row_id: Box<dyn Fn(&Row) -> RowId>,
    row_ids: Vec<RowId>,
    row_indices: HashMap<RowId, usize>,
    row_element_ids: Vec<usize>,
    next_row_element_id: usize,
    display_order: Vec<usize>,
    display_indices: Vec<usize>,
    columns: Vec<TableColumn<Row>>,
    column_ids: Vec<SharedString>,
    selection_mode: SelectionMode,
    active_cell: (Option<RowId>, SharedString),
    selection_anchor: Option<RowId>,
    hovered_row: Option<usize>,
    sort: Option<(SharedString, TableSortDirection)>,
    focus: FocusHandle,
    focus_subscription: Option<Subscription>,
    #[cfg(any(debug_assertions, feature = "test-support"))]
    rendered_active_descendant: Cell<Option<(Option<usize>, usize)>>,
    reveal: Reveal,
    selected_rows: HashSet<RowId>,
    widths: HashMap<SharedString, f32>,
    schema_revision: usize,
    resize: Option<ColumnResize>,
    horizontal_scroll: ScrollHandle,
    vertical_scroll: UniformListScrollHandle,
    empty_text: SharedString,
}

impl<Row: 'static, RowId: Clone + Eq + Hash + 'static> DataTable<Row, RowId> {
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        rows: Vec<Row>,
        row_id: impl Fn(&Row) -> RowId + 'static,
        columns: Vec<TableColumn<Row>>,
        selection_mode: SelectionMode,
        cx: &mut Context<Self>,
    ) -> Result<Self, DataTableError> {
        let _group =
            tracing::info_span!("table-set-rows", rows = rows.len(), columns = columns.len())
                .entered();
        let column_ids = validate_columns(&columns).map_err(snapshot_refused)?;
        let row_ids = validate_rows(&rows, &row_id).map_err(snapshot_refused)?;
        let display_order: Vec<_> = (0..rows.len()).collect();
        let row_indices = index_ids(&row_ids);
        let active_cell = (row_ids.first().cloned(), column_ids[0].clone());
        let table = Self {
            id: id.into(),
            name: name.into(),
            rows,
            row_id: Box::new(row_id),
            row_ids,
            row_indices,
            row_element_ids: display_order.clone(),
            next_row_element_id: display_order.len(),
            display_indices: display_order.clone(),
            display_order,
            columns,
            column_ids,
            selection_mode,
            active_cell,
            selection_anchor: None,
            hovered_row: None,
            sort: None,
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
            focus_subscription: None,
            #[cfg(any(debug_assertions, feature = "test-support"))]
            rendered_active_descendant: Cell::new(None),
            reveal: Reveal::Keep,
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
        Some(&self.active_cell)
    }

    pub fn selected_rows(&self) -> &HashSet<RowId> {
        &self.selected_rows
    }

    /// Returns the sorted column and direction, or `None` in snapshot order.
    pub fn sort(&self) -> Option<(SharedString, TableSortDirection)> {
        self.sort.clone()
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
        self.columns = columns;
        self.column_ids = column_ids;
        self.replace_rows(rows, row_ids, cx);
        Ok(())
    }

    fn replace_rows(&mut self, rows: Vec<Row>, row_ids: Vec<RowId>, cx: &mut Context<Self>) {
        let anchor = UniformAnchor::capture(&self.vertical_scroll, |index| {
            self.row_id_at(index).cloned()
        });
        let old_position = self.active_row_index();
        let row_indices = index_ids(&row_ids);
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
        self.rows = rows;
        self.row_ids = row_ids;
        self.row_indices = row_indices;

        if let Some((id, _)) = &self.sort
            && !self
                .columns
                .iter()
                .any(|column| column.id == *id && column.comparator.is_some())
        {
            cx.emit(TableSortChanged {
                column_id: id.clone(),
                direction: None,
            });
            self.sort = None;
        }
        self.apply_sort();
        anchor.restore(&self.vertical_scroll, self.rows.len(), |id| {
            self.display_index(&id)
        });

        let row = self.active_cell.0.as_ref().and_then(|id| {
            self.display_index(id).or_else(|| {
                old_position
                    .filter(|_| !self.rows.is_empty())
                    .map(|index| index.min(self.rows.len() - 1))
            })
        });
        let column = self.column_index(&self.active_cell.1);
        if column.is_none()
            || old_position != row
            || self.active_cell.0.as_ref() != row.and_then(|index| self.row_id_at(index))
        {
            self.set_active(row, column.unwrap_or(0), Reveal::Keep, cx);
        }
        if self
            .selection_anchor
            .as_ref()
            .is_some_and(|id| !self.row_indices.contains_key(id))
        {
            self.selection_anchor = None;
        }
        let previous_count = self.selected_rows.len();
        self.selected_rows
            .retain(|id| self.row_indices.contains_key(id));
        if self.selected_rows.len() != previous_count {
            self.emit_selection(cx);
        }
        tracing::debug!("applied table snapshot");
        cx.notify();
    }

    fn column_index(&self, id: &SharedString) -> Option<usize> {
        self.column_ids.iter().position(|column_id| column_id == id)
    }

    fn display_index(&self, id: &RowId) -> Option<usize> {
        self.row_indices
            .get(id)
            .map(|&index| self.display_indices[index])
    }

    fn active_row_index(&self) -> Option<usize> {
        self.active_cell
            .0
            .as_ref()
            .and_then(|id| self.display_index(id))
    }

    fn active_column_index(&self) -> usize {
        self.column_index(&self.active_cell.1)
            .expect("active table column")
    }

    fn focused_active_cell(&self, window: &Window) -> Option<(Option<usize>, usize)> {
        self.focus
            .is_focused(window)
            .then(|| (self.active_row_index(), self.active_column_index()))
    }

    fn set_active(
        &mut self,
        row: Option<usize>,
        column: usize,
        reveal: Reveal,
        cx: &mut Context<Self>,
    ) {
        let next = (
            row.and_then(|index| self.row_id_at(index).cloned()),
            self.column_ids[column].clone(),
        );
        let changed = self.active_cell != next;
        if changed {
            self.active_cell = next;
            tracing::trace!(row, column, "table active cell moved");
        }
        if reveal == Reveal::Nearest {
            self.reveal_active(cx);
        } else if changed {
            cx.notify();
        }
    }

    fn reveal_active(&mut self, cx: &mut Context<Self>) {
        self.reveal = Reveal::Nearest;
        let index = self.active_row_index();
        tracing::trace!(index, column = self.active_column_index(), reveal = ?Reveal::Nearest, "table reveal requested");
        if let Some(index) = index {
            self.vertical_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// Moves to a body cell and applies the row selection gesture.
    pub fn select_cell(
        &mut self,
        row_id: &RowId,
        column_id: &SharedString,
        gesture: TableSelectionGesture,
        cx: &mut Context<Self>,
    ) {
        if let (Some(row), Some(column)) =
            (self.display_index(row_id), self.column_index(column_id))
        {
            self.select_at(row, column, gesture, cx);
        }
    }

    fn select_at(
        &mut self,
        row: usize,
        column: usize,
        gesture: TableSelectionGesture,
        cx: &mut Context<Self>,
    ) {
        use TableSelectionGesture::*;

        let anchor = self
            .selection_anchor
            .as_ref()
            .and_then(|id| self.display_index(id))
            .or_else(|| self.active_row_index())
            .unwrap_or(row);
        self.set_active(Some(row), column, Reveal::Nearest, cx);
        let id = self.row_id_at(row).expect("valid table row").clone();
        let gesture = match self.selection_mode {
            SelectionMode::Single => Replace,
            SelectionMode::Multiple => gesture,
        };
        let changed = match gesture {
            Replace => {
                self.selection_anchor = Some(id.clone());
                self.replace_selection(HashSet::from([id]))
            }
            Toggle => {
                self.selection_anchor = Some(id.clone());
                if !self.selected_rows.remove(&id) {
                    self.selected_rows.insert(id);
                }
                true
            }
            Extend => {
                self.selection_anchor = self.row_id_at(anchor).cloned();
                let selected = self.display_order[row.min(anchor)..=row.max(anchor)]
                    .iter()
                    .map(|&index| self.row_ids[index].clone())
                    .collect();
                self.replace_selection(selected)
            }
        };
        if changed {
            self.emit_selection(cx);
        }
    }

    fn replace_selection(&mut self, selected: HashSet<RowId>) -> bool {
        if self.selected_rows == selected {
            return false;
        }
        self.selected_rows = selected;
        true
    }

    fn emit_selection(&self, cx: &mut Context<Self>) {
        tracing::trace!(count = self.selected_rows.len(), "table selection changed");
        cx.emit(TableSelectionChanged {
            selected_ids: self.selected_rows.clone(),
            active_id: self.active_cell.0.clone(),
        });
        cx.notify();
    }

    fn copy_rows(&self, via: &'static str, cx: &mut App) {
        if self.selected_rows.is_empty() {
            return;
        }
        let _group = tracing::info_span!(
            "table-copy",
            rows = self.selected_rows.len(),
            columns = self.columns.len(),
            via
        )
        .entered();
        let rows = self
            .display_order
            .iter()
            .copied()
            .filter(|&index| self.selected_rows.contains(&self.row_ids[index]));
        let mut text = String::new();
        for (line, index) in rows.enumerate() {
            if line > 0 {
                text.push('\n');
            }
            for (field, column) in self.columns.iter().enumerate() {
                if field > 0 {
                    text.push('\t');
                }
                let value = column
                    .format(&self.rows[index])
                    .expect("validated table formatter");
                if value.contains(['\t', '\r', '\n', '"']) {
                    text.push('"');
                    text.push_str(&value.replace('"', "\"\""));
                    text.push('"');
                } else {
                    text.push_str(&value);
                }
            }
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        tracing::debug!("copied table rows");
    }

    fn copy_menu(&self, cx: &App) -> Menu {
        Menu::new("data-table-context-menu").action_disabled(
            yard_i18n::t(cx, "yard_ui.copy"),
            Box::new(CopyTableRows { from_menu: true }),
            Some(self.focus.clone()),
            self.selected_rows.is_empty(),
        )
    }

    fn open_copy_menu(&self, via: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let row_height = Space::S24.px(window, cx);
        let widths = self.column_widths(window, cx);
        let index = self.active_row_index();
        let column = self.active_column_index();
        tracing::trace!(index, column, reveal = ?Reveal::Nearest, "table reveal requested");
        let start: Pixels = widths[..column].iter().copied().sum();
        let width = widths[column];
        let viewport = self.horizontal_scroll.bounds();
        reveal_column(
            &self.horizontal_scroll,
            viewport.size.width,
            widths.iter().copied().sum(),
            start,
            width,
        );
        let x = viewport.left() + start + self.horizontal_scroll.offset().x;
        let y = index.map_or(viewport.top(), |row| {
            let mut state = self.vertical_scroll.0.borrow_mut();
            state.deferred_scroll_to_item = None;
            let scroll = &state.base_handle;
            let offset = scroll.offset();
            let row_start = row_height * row;
            let target = reveal_offset(
                -offset.y,
                scroll.bounds().size.height,
                row_height * self.rows.len(),
                row_start,
                row_height,
            );
            scroll.set_offset(point(offset.x, -target));
            scroll.bounds().top() + row_start - target
        });
        let bounds = Bounds::new(point(x, y), size(width, row_height));
        self.copy_menu(cx).open_at(window, cx, bounds, via, None);
        cx.notify();
        cx.stop_propagation();
    }

    fn column_widths(&self, window: &Window, cx: &App) -> Vec<Pixels> {
        self.columns
            .iter()
            .map(|column| column.width.step.px(window, cx) * self.width_factor(column))
            .collect()
    }

    pub fn select_active_row(&mut self, cx: &mut Context<Self>) {
        if let Some(row) = self.active_row_index() {
            self.select_at(
                row,
                self.active_column_index(),
                TableSelectionGesture::Toggle,
                cx,
            );
        }
    }

    pub fn select_all_rows(&mut self, cx: &mut Context<Self>) {
        if self.selection_mode == SelectionMode::Multiple
            && self.selected_rows.len() != self.rows.len()
        {
            self.selected_rows = self.row_ids.iter().cloned().collect();
            self.emit_selection(cx);
        }
    }

    /// Moves by a signed number of rows, with the header preceding the first row.
    pub fn move_active_row(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        let row = self.active_row_index().map_or(0, |index| index + 1);
        let mut next = row.saturating_add_signed(delta).min(self.rows.len());
        if extend && delta < 0 && row > 0 {
            next = next.max(1);
            if next == row {
                self.reveal_active(cx);
                return;
            }
        }
        self.move_to(next.checked_sub(1), self.active_column_index(), extend, cx);
    }

    fn move_to(&mut self, row: Option<usize>, column: usize, extend: bool, cx: &mut Context<Self>) {
        if let Some(row) = row
            && extend
            && self.selection_mode == SelectionMode::Multiple
        {
            self.select_at(row, column, TableSelectionGesture::Extend, cx);
        } else {
            self.set_active(row, column, Reveal::Nearest, cx);
        }
    }

    fn move_cursor(&mut self, action: &MoveTableCursor, window: &Window, cx: &mut Context<Self>) {
        use CursorMovement::*;

        let mut row = self.active_row_index();
        let column = self.active_column_index();
        let last_column = self.columns.len() - 1;
        let next_column = match action.movement {
            Up | Down => {
                let delta = if matches!(action.movement, Up) { -1 } else { 1 };
                self.move_active_row(delta, action.extend, cx);
                return;
            }
            PageUp | PageDown => {
                let viewport = self
                    .vertical_scroll
                    .0
                    .borrow()
                    .base_handle
                    .bounds()
                    .size
                    .height;
                let page = (viewport / Space::S24.px(window, cx)).floor().max(1.) as usize;
                let index = match action.movement {
                    PageUp => row.map(|row| row.saturating_sub(page)),
                    _ => self.rows.len().checked_sub(1).map(|last| {
                        row.map_or(page - 1, |row| row.saturating_add(page))
                            .min(last)
                    }),
                };
                self.move_to(index, column, action.extend, cx);
                return;
            }
            Left => column.saturating_sub(1),
            Right => (column + 1).min(last_column),
            RowStart => 0,
            RowEnd => last_column,
            FirstCell => {
                row = (!self.rows.is_empty()).then_some(0);
                0
            }
            LastCell => {
                row = self.rows.len().checked_sub(1);
                last_column
            }
        };
        let extend = action.extend && !matches!(action.movement, Left | Right);
        self.move_to(row, next_column, extend, cx);
    }

    fn sort_direction(&self, column_id: &SharedString) -> Option<TableSortDirection> {
        self.sort
            .as_ref()
            .and_then(|(id, direction)| (id == column_id).then_some(*direction))
    }

    /// Cycles a sortable column through ascending, descending, and snapshot order.
    pub fn cycle_sort(&mut self, column_id: &SharedString, cx: &mut Context<Self>) {
        use TableSortDirection::*;

        let Some(column) = self.column_index(column_id) else {
            return;
        };
        if self.columns[column].comparator.is_none() {
            return;
        }
        let direction = match self.sort_direction(column_id) {
            None => Some(Ascending),
            Some(Ascending) => Some(Descending),
            Some(Descending) => None,
        };
        let _span = tracing::info_span!(
            "table-sort",
            column,
            direction = sort_label(direction),
            rows = self.rows.len(),
        )
        .entered();
        self.sort = direction.map(|direction| (column_id.clone(), direction));
        self.apply_sort();
        tracing::debug!("applied table sort");
        self.reveal_active(cx);
        cx.emit(TableSortChanged {
            column_id: column_id.clone(),
            direction,
        });
    }

    fn apply_sort(&mut self) {
        self.display_order.clear();
        self.display_order.extend(0..self.rows.len());
        if let Some((id, direction)) = &self.sort
            && let Some(column) = self.column_index(id)
            && let Some(compare) = &self.columns[column].comparator
        {
            self.display_order.sort_by(|&left, &right| match direction {
                TableSortDirection::Ascending => compare(&self.rows[left], &self.rows[right]),
                TableSortDirection::Descending => compare(&self.rows[right], &self.rows[left]),
            });
        }
        self.display_indices.resize(self.rows.len(), 0);
        for (display, &input) in self.display_order.iter().enumerate() {
            self.display_indices[input] = display;
        }
    }

    fn click_header(
        &mut self,
        id: &SharedString,
        revision: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if revision == self.schema_revision
            && let Some(index) = self.column_index(id)
        {
            self.focus.focus(window, cx);
            if self.columns[index].comparator.is_some() {
                self.set_active(None, index, Reveal::Keep, cx);
                self.cycle_sort(id, cx);
            } else {
                self.set_active(None, index, Reveal::Nearest, cx);
            }
        }
    }

    fn activate_cell(&mut self, via: TableRowActivation, cx: &mut Context<Self>) {
        let Some(row_id) = &self.active_cell.0 else {
            self.cycle_sort(&self.active_cell.1.clone(), cx);
            return;
        };
        let column = self.active_column_index();
        let source = match via {
            TableRowActivation::Key => "key",
            TableRowActivation::DoubleClick => "click",
        };
        let _span = tracing::info_span!("table-activate", column, via = source).entered();
        cx.emit(TableRowActivated {
            row_id: row_id.clone(),
            column_id: self.active_cell.1.clone(),
            via,
        });
        tracing::debug!("table row activated");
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
        let vertical_scroll = self.vertical_scroll.0.borrow();
        let vertical = (!self.rows.is_empty()).then_some(&vertical_scroll.base_handle);
        if scroll_wheel_step(event, window, Some(&self.horizontal_scroll), vertical).is_some() {
            cx.notify();
            cx.stop_propagation();
        }
    }

    fn grid_node(&self) -> TableNode {
        TableNode::Grid {
            name: self.name.clone(),
            rows: self.rows.len() + 1,
            columns: self.columns.len(),
            multiple: self.selection_mode == SelectionMode::Multiple,
        }
    }

    fn row_node(&self, index: Option<usize>) -> TableNode {
        TableNode::Row {
            index: index.map_or(0, |index| index + 1),
            selected: index.map(|index| {
                self.selected_rows
                    .contains(&self.row_ids[self.display_order[index]])
            }),
        }
    }

    fn cell_node(
        &self,
        row: Option<usize>,
        column: usize,
        label: SharedString,
        cx: &App,
    ) -> TableNode {
        let selected = row.map(|index| {
            self.selected_rows
                .contains(&self.row_ids[self.display_order[index]])
        });
        let sort = if row.is_none() {
            self.sort_direction(&self.column_ids[column])
        } else {
            None
        };
        let description = match row {
            None if self.columns[column].comparator.is_some() => Some(yard_i18n::t(
                cx,
                match sort {
                    Some(TableSortDirection::Ascending) => "yard_ui.table_ascending",
                    Some(TableSortDirection::Descending) => "yard_ui.table_descending",
                    None => "yard_ui.table_not_sorted",
                },
            )),
            Some(row)
                if self.active_row_index() == Some(row)
                    && self.active_cell.1 == self.column_ids[column] =>
            {
                Some(yard_i18n::t_with(
                    cx,
                    if selected == Some(true) {
                        "yard_ui.table_selected_cell"
                    } else {
                        "yard_ui.table_cell"
                    },
                    &[
                        ("row", &(row + 1).to_string()),
                        ("column", &(column + 1).to_string()),
                    ],
                ))
            }
            _ => None,
        };
        TableNode::Cell {
            column,
            label,
            selected,
            sort,
            description,
        }
    }

    #[cfg(any(debug_assertions, feature = "test-support"))]
    pub fn debug_a11y_snapshot(&self, window: &Window, cx: &App) -> gpui::accesskit::TreeUpdate {
        use gpui::accesskit::{TreeId, TreeInfo, TreeUpdate};
        use std::hash::{DefaultHasher, Hasher};

        let node_id = |row: Option<usize>, column: Option<&SharedString>| {
            let mut hash = DefaultHasher::new();
            (&self.id, row, column).hash(&mut hash);
            NodeId(hash.finish())
        };
        let grid = node_id(None, None);
        // The headless platform does not activate AccessKit. Read the claim
        // recorded by the render branches rather than infer a second one here.
        let claimed = self.rendered_active_descendant.get();
        let mut descendant = None;
        let mut nodes = Vec::new();
        let mut row_children = Vec::new();
        let row_height = Space::S24.px(window, cx);
        let scroll = &self.vertical_scroll.0.borrow().base_handle;
        let top = -scroll.offset().y.to_f64();
        let bottom = top + scroll.bounds().size.height.to_f64();
        let height = row_height.to_f64();
        let first = (top / height).floor() as usize;
        let end = ((bottom / height).ceil() as usize).min(self.rows.len());
        for row in std::iter::once(None).chain((first..end).map(Some)) {
            let element_row = row.map_or(0, |index| {
                self.row_element_ids[self.display_order[index]] + 1
            });
            let row_id = node_id(Some(element_row), None);
            row_children.push(row_id);
            let mut children = Vec::with_capacity(self.columns.len());
            for (index, column) in self.columns.iter().enumerate() {
                let id = node_id(Some(element_row), Some(&column.id));
                children.push(id);
                if claimed == Some((row, index)) {
                    descendant = Some(id);
                }
                let label = match row {
                    Some(index) => column
                        .format(&self.rows[self.display_order[index]])
                        .expect("validated table formatter"),
                    None => column.title.clone(),
                };
                nodes.push((id, self.cell_node(row, index, label, cx).build()));
            }
            let mut node = self.row_node(row).build();
            node.set_children(children);
            nodes.push((row_id, node));
        }
        let mut root = self.grid_node().build();
        root.set_children(row_children);
        if let Some(descendant) = descendant {
            root.set_active_descendant(descendant);
        }
        nodes.push((grid, root));
        let focus = if self.focus.is_focused(window) {
            descendant.unwrap_or(grid)
        } else {
            grid
        };
        TreeUpdate {
            nodes,
            tree: Some(TreeInfo::new(grid)),
            tree_id: TreeId::ROOT,
            focus,
        }
    }

    fn render_header(
        &self,
        widths: &[Pixels],
        height: Pixels,
        descendant: ActiveDescendant,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = self.id.clone();
        let border = color("border_variant", cx);
        let padding = Space::S4.px(window, cx);
        let divider_width = Space::S8.px(window, cx);
        let title_inset = Space::S12.px(window, cx);
        let active_header = self.active_cell.0.is_none();
        let active_column = self.active_column_index();
        let focused_active = self.focused_active_cell(window);
        let keyboard_focus = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let element = h_flex()
            .id("header")
            .debug_selector(move || format!("{id}/header"))
            .w_full()
            .h(height)
            .flex_none()
            .border_b_1()
            .when_some(border, |header, border| header.border_color(border))
            .children(self.columns.iter().zip(widths).enumerate().map(
                |(index, (column, &width))| {
                    let column_id = column.id.clone();
                    let accessible_id = column_id.clone();
                    let table = cx.weak_entity();
                    let resize_id = column_id.clone();
                    let active = active_header && index == active_column;
                    let direction = self.sort_direction(&column.id);
                    let schema_revision = self.schema_revision;
                    let selector = format!("{}/header/{}", self.id, column.id);
                    let divider_id =
                        SharedString::from(format!("{}/divider/{}", self.id, column.id));
                    let padding = padding.min(width / 2.);
                    let element = h_flex()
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
                        .when_some(direction, |cell, direction| {
                            cell.child(
                                Icon::new(match direction {
                                    TableSortDirection::Ascending => IconName::ArrowUp,
                                    TableSortDirection::Descending => IconName::ArrowDown,
                                })
                                .size(IconSize::XSmall)
                                .color(TextColor::Muted)
                                .into_any_element(),
                            )
                        })
                        .when(active && keyboard_focus, |cell| cell.child(active_ring(cx)))
                        .when(focused_active == Some((None, index)), |cell| {
                            #[cfg(any(debug_assertions, feature = "test-support"))]
                            self.rendered_active_descendant.set(Some((None, index)));
                            cell.aria_active_descendant()
                        })
                        .on_click(cx.listener(move |table, _: &gpui::ClickEvent, window, cx| {
                            table.click_header(&column_id, schema_revision, window, cx);
                        }))
                        .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
                            let _ = table.update(cx, |table, cx| {
                                table.click_header(&accessible_id, schema_revision, window, cx);
                            });
                        })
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
                                    .block_mouse_except_scroll()
                                    .cursor(CursorStyle::ResizeLeftRight)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |table, event, _, cx| {
                                            table.begin_resize(
                                                &resize_id,
                                                schema_revision,
                                                event,
                                                cx,
                                            );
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
                        });
                    self.cell_node(None, index, column.title.clone(), cx)
                        .attach(element)
                },
            ));
        self.row_node(None).attach_with(element, move |row| {
            if focused_active == Some((None, active_column)) {
                descendant.capture(active_column, row);
            }
        })
    }

    fn render_rows(
        &self,
        range: Range<usize>,
        widths: &[Pixels],
        height: Pixels,
        descendant: &ActiveDescendant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        tracing::trace!(
            first = range.start,
            count = range.len(),
            "building table rows"
        );
        let padding = Space::S4.px(window, cx);
        let hover = color("ghost_element_hover", cx);
        let selected_color = color("ghost_element_selected", cx);
        let active_row = self.active_row_index();
        let active_column = self.active_column_index();
        let focused_active = self.focused_active_cell(window);
        let keyboard_focus = self.focus.is_focused(window) && window.last_input_was_keyboard();
        range
            .map(|index| {
                let input_index = self.display_order[index];
                let row_id = &self.row_ids[input_index];
                let row = &self.rows[input_index];
                let selected = self.selected_rows.contains(row_id);
                let active = active_row == Some(index);
                let element_id = self.row_element_ids[input_index];
                let background = if selected {
                    selected_color
                } else {
                    hover.filter(|_| self.hovered_row == Some(element_id))
                };
                let row_selector = format!("{}/row/{index}", self.id);
                let element = h_flex()
                    .id(element_id)
                    .debug_selector(move || row_selector)
                    .w_full()
                    .h(height)
                    .when_some(background, |row, background| row.bg(background))
                    .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
                    .on_hover(cx.listener(move |table, &hovered: &bool, _, cx| {
                        tracing::trace!(row = index, hovered, "table row hover");
                        if hovered {
                            table.hovered_row = Some(element_id);
                            cx.notify();
                        } else if table.hovered_row == Some(element_id) {
                            table.hovered_row = None;
                            cx.notify();
                        }
                    }))
                    .children(self.columns.iter().zip(widths).enumerate().map(
                        |(column_index, (column, &width))| {
                            let id = column.id.clone();
                            let row_id = row_id.clone();
                            let menu_row_id = row_id.clone();
                            let menu_column_id = id.clone();
                            let table = cx.weak_entity();
                            let selector = format!("{}/cell/{index}/{}", self.id, id);
                            let is_active = active && column_index == active_column;
                            let label = column.format(row).expect("validated table formatter");
                            let element = h_flex()
                                .id(id.clone())
                                .debug_selector(move || selector)
                                .relative()
                                .flex_none()
                                .w(width)
                                .h_full()
                                .overflow_hidden()
                                .items_center()
                                .px(padding.min(width / 2.))
                                .child(column.render_cell(row, &label, window, cx))
                                .when(is_active && keyboard_focus, |cell| {
                                    cell.child(active_ring(cx))
                                })
                                .when(
                                    focused_active == Some((Some(index), column_index)),
                                    |cell| {
                                        #[cfg(any(debug_assertions, feature = "test-support"))]
                                        self.rendered_active_descendant
                                            .set(Some((Some(index), column_index)));
                                        cell.aria_active_descendant()
                                    },
                                )
                                .on_click(cx.listener(
                                    move |table, event: &gpui::ClickEvent, window, cx| {
                                        table.focus.focus(window, cx);
                                        table.select_cell(
                                            &row_id,
                                            &id,
                                            selection_gesture(event.modifiers()),
                                            cx,
                                        );
                                        if event.click_count() == 2
                                            && table.active_cell.0.as_ref() == Some(&row_id)
                                            && table.active_cell.1 == id
                                        {
                                            table
                                                .activate_cell(TableRowActivation::DoubleClick, cx);
                                        }
                                    },
                                ));
                            let element =
                                attach_context_menu(element, false, move |_, window, cx| {
                                    table
                                        .update(cx, |table, cx| {
                                            let row = table.display_index(&menu_row_id)?;
                                            let column = table.column_index(&menu_column_id)?;
                                            table.focus.focus(window, cx);
                                            if table.selected_rows.contains(&menu_row_id) {
                                                table.set_active(
                                                    Some(row),
                                                    column,
                                                    Reveal::Nearest,
                                                    cx,
                                                );
                                            } else {
                                                table.select_at(
                                                    row,
                                                    column,
                                                    TableSelectionGesture::Replace,
                                                    cx,
                                                );
                                            }
                                            Some((table.copy_menu(cx), None))
                                        })
                                        .ok()
                                        .flatten()
                                });
                            self.cell_node(Some(index), column_index, label, cx)
                                .attach(element)
                        },
                    ));
                let descendant = descendant.clone();
                self.row_node(Some(index))
                    .attach_with(element, move |row| {
                        if focused_active == Some((Some(index), active_column)) {
                            descendant.capture(active_column, row);
                        }
                    })
                    .into_any_element()
            })
            .collect()
    }
}

impl<Row: 'static, RowId: Eq + Hash + 'static> EventEmitter<TableSelectionChanged<RowId>>
    for DataTable<Row, RowId>
{
}

impl<Row: 'static, RowId: 'static> Focusable for DataTable<Row, RowId> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<Row: 'static, RowId: 'static> EventEmitter<TableSortChanged> for DataTable<Row, RowId> {}
impl<Row: 'static, RowId: 'static> EventEmitter<TableRowActivated<RowId>>
    for DataTable<Row, RowId>
{
}
impl<Row: 'static, RowId: 'static> EventEmitter<TableColumnWidthChanged> for DataTable<Row, RowId> {}

impl<Row: 'static, RowId: Clone + Eq + Hash + 'static> Render for DataTable<Row, RowId> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(any(debug_assertions, feature = "test-support"))]
        self.rendered_active_descendant.set(None);
        if self.focus_subscription.is_none() {
            self.focus_subscription =
                Some(cx.on_focus(&self.focus, window, |table, window, cx| {
                    if window.last_input_was_keyboard() {
                        table.reveal_active(cx);
                    }
                }));
        }
        let row_height = Space::S24.px(window, cx);
        let widths = self.column_widths(window, cx);
        let reveal = std::mem::replace(&mut self.reveal, Reveal::Keep);
        let column_to_reveal = (reveal == Reveal::Nearest).then(|| {
            let column = self.active_column_index();
            let start: Pixels = widths[..column].iter().copied().sum();
            (start, widths[column])
        });
        let strip_width: Pixels = widths.iter().copied().sum();
        let list_id = ElementId::from((ElementId::from(self.id.clone()), "rows"));
        let descendant = ActiveDescendant::default();
        let header = self.render_header(&widths, row_height, descendant.clone(), window, cx);

        let body = if self.rows.is_empty() {
            div().flex_1().min_h_0().into_any_element()
        } else {
            let table = cx.weak_entity();
            let descendant = descendant.clone();
            let mut list = uniform_list(list_id, self.rows.len(), move |range, window, cx| {
                table
                    .update(cx, |table, cx| {
                        table.render_rows(range, &widths, row_height, &descendant, window, cx)
                    })
                    .unwrap_or_default()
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
                    scrollbars(
                        ScrollAxes::Vertical,
                        (ElementId::from(self.id.clone()), "vertical-scrollbar"),
                        &self.vertical_scroll,
                    ),
                    window,
                    cx,
                )
                .into_any_element()
        };

        let preview = cx.listener(Self::preview_resize);
        let finish = cx.listener(|table, event, _, cx| table.finish_resize(event, cx));
        let horizontal_scroll = self.horizontal_scroll.clone();
        let show_accessible_menu = cx.listener(|table, _: &(), window, cx| {
            table.open_copy_menu("accessibility", window, cx);
        });
        let grid = div()
            .id(self.id.clone())
            .track_focus(&self.focus)
            .key_context("YardDataTable")
            .on_action(cx.listener(|table, action: &MoveTableCursor, window, cx| {
                table.move_cursor(action, window, cx);
            }))
            .on_action(cx.listener(|table, _: &SelectTableRow, _, cx| {
                if table.active_cell.0.is_some() {
                    table.select_active_row(cx);
                } else {
                    table.cycle_sort(&table.active_cell.1.clone(), cx);
                }
            }))
            .on_action(cx.listener(|table, _: &ActivateTableCell, _, cx| {
                table.activate_cell(TableRowActivation::Key, cx)
            }))
            .on_action(
                cx.listener(|table, _: &SelectAllTableRows, _, cx| table.select_all_rows(cx)),
            )
            .on_action(cx.listener(|table, action: &CopyTableRows, _, cx| {
                table.copy_rows(if action.from_menu { "menu" } else { "key" }, cx);
            }))
            .on_action(cx.listener(|table, _: &OpenContextMenu, window, cx| {
                table.open_copy_menu("keyboard", window, cx);
            }))
            .on_action(cx.listener(|table, _: &AccessibleContextMenu, window, cx| {
                table.open_copy_menu("accessibility", window, cx);
            }))
            .on_a11y_action(
                gpui::accesskit::Action::ShowContextMenu,
                move |_, window, cx| show_accessible_menu(&(), window, cx),
            )
            .relative()
            .size_full()
            .overflow_hidden()
            .on_scroll(
                cx.listener(|table, event, window, cx| table.scroll_wheel(event, window, cx)),
            )
            .child(
                canvas(
                    move |bounds, _, _| {
                        if let Some((start, width)) = column_to_reveal {
                            reveal_column(
                                &horizontal_scroll,
                                bounds.size.width,
                                strip_width,
                                start,
                                width,
                            );
                        }
                    },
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
                .absolute()
                .inset_0(),
            )
            .child(horizontal_viewport)
            .child(body_overlay)
            .custom_scrollbars(
                scrollbars(
                    ScrollAxes::Horizontal,
                    (ElementId::from(self.id.clone()), "horizontal-scrollbar"),
                    &self.horizontal_scroll,
                ),
                window,
                cx,
            );
        self.grid_node()
            .attach_with(grid, move |node| descendant.write(node))
    }
}

fn selection_gesture(modifiers: Modifiers) -> TableSelectionGesture {
    let toggle = if cfg!(target_os = "macos") {
        modifiers.platform
    } else {
        modifiers.control
    };
    if modifiers.shift {
        TableSelectionGesture::Extend
    } else if toggle {
        TableSelectionGesture::Toggle
    } else {
        TableSelectionGesture::Replace
    }
}

fn reveal_column(
    handle: &ScrollHandle,
    viewport: Pixels,
    total: Pixels,
    start: Pixels,
    width: Pixels,
) {
    let offset = handle.offset();
    let target = reveal_offset(-offset.x, viewport, total, start, width);
    handle.set_offset(point(-target, offset.y));
}

fn reveal_offset(
    current: Pixels,
    viewport: Pixels,
    total: Pixels,
    start: Pixels,
    width: Pixels,
) -> Pixels {
    let end = start + width;
    let target = if width >= viewport || start < current {
        start
    } else if end > current + viewport {
        end - viewport
    } else {
        current
    };
    target.clamp(Pixels::ZERO, (total - viewport).max(Pixels::ZERO))
}

fn active_ring(cx: &App) -> Div {
    div()
        .absolute()
        .inset_0()
        .border_1()
        .border_color(crate::palette(cx).border_focused)
}

enum TableNode {
    Grid {
        name: SharedString,
        rows: usize,
        columns: usize,
        multiple: bool,
    },
    Row {
        index: usize,
        selected: Option<bool>,
    },
    Cell {
        column: usize,
        label: SharedString,
        selected: Option<bool>,
        sort: Option<TableSortDirection>,
        description: Option<SharedString>,
    },
}

impl TableNode {
    fn role(&self) -> Role {
        match self {
            Self::Grid { .. } => Role::Grid,
            Self::Row { .. } => Role::Row,
            Self::Cell { selected: None, .. } => Role::ColumnHeader,
            Self::Cell { .. } => Role::GridCell,
        }
    }

    fn write(self, node: &mut Node) {
        match self {
            Self::Grid {
                name,
                rows,
                columns,
                multiple,
            } => {
                node.set_label(name.to_string());
                node.set_row_count(rows);
                node.set_column_count(columns);
                if multiple {
                    node.set_multiselectable();
                }
            }
            Self::Row { index, selected } => {
                node.set_row_index(index);
                if let Some(selected) = selected {
                    node.set_selected(selected);
                }
            }
            Self::Cell {
                column,
                label,
                selected,
                sort,
                description,
            } => {
                node.set_column_index(column);
                node.set_label(label.to_string());
                if let Some(selected) = selected {
                    node.set_selected(selected);
                }
                if let Some(direction) = sort {
                    node.set_sort_direction(match direction {
                        TableSortDirection::Ascending => SortDirection::Ascending,
                        TableSortDirection::Descending => SortDirection::Descending,
                    });
                }
                if let Some(description) = description {
                    node.set_description(description.to_string());
                }
            }
        }
    }

    #[cfg(any(debug_assertions, feature = "test-support"))]
    fn build(self) -> Node {
        let mut node = Node::new(self.role());
        self.write(&mut node);
        node
    }

    fn attach(self, element: Stateful<Div>) -> Stateful<Div> {
        self.attach_with(element, |_| {})
    }

    fn attach_with(
        self,
        element: Stateful<Div>,
        after: impl FnOnce(&mut Node) + 'static,
    ) -> Stateful<Div> {
        element
            .role(self.role())
            .a11y_synthetic_children(move |builder| {
                let node = builder.parent_node();
                self.write(node);
                after(node);
            })
    }
}

#[derive(Clone, Default)]
struct ActiveDescendant(Rc<Cell<Option<NodeId>>>);

impl ActiveDescendant {
    fn capture(&self, column: usize, row: &Node) {
        self.0.set(row.children().get(column).copied());
    }

    fn write(&self, grid: &mut Node) {
        if let Some(id) = self.0.get() {
            grid.set_active_descendant(id);
        }
    }
}

fn index_ids<RowId: Clone + Eq + Hash>(ids: &[RowId]) -> HashMap<RowId, usize> {
    ids.iter()
        .cloned()
        .enumerate()
        .map(|(index, id)| (id, index))
        .collect()
}

fn sort_label(direction: Option<TableSortDirection>) -> &'static str {
    match direction {
        Some(TableSortDirection::Ascending) => "ascending",
        Some(TableSortDirection::Descending) => "descending",
        None => "original",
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
