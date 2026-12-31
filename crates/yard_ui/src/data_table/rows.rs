use std::{collections::HashMap, hash::Hash};

use super::{Comparator, DataTableError, TableSortDirection};
use crate::row_selection::RowOrder;

pub(super) struct CheckedRows<Row, RowId> {
    rows: Vec<Row>,
    ids: Vec<RowId>,
    indices: HashMap<RowId, usize>,
}

impl<Row, RowId: Clone + Eq + Hash> CheckedRows<Row, RowId> {
    fn new(rows: Vec<Row>, row_id: &dyn Fn(&Row) -> RowId) -> Result<Self, DataTableError> {
        let ids: Vec<_> = rows.iter().map(row_id).collect();
        let indices: HashMap<_, _> = ids
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, id)| (id, index))
            .collect();
        if indices.len() != ids.len() {
            return Err(DataTableError::DuplicateRowId);
        }
        Ok(Self { rows, ids, indices })
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct RowRef<'a, Row, RowId> {
    pub(super) id: &'a RowId,
    pub(super) element_id: usize,
    pub(super) source_index: usize,
    pub(super) row: &'a Row,
}

pub(super) struct RowModel<Row, RowId> {
    source: CheckedRows<Row, RowId>,
    row_id: Box<dyn Fn(&Row) -> RowId>,
    element_ids: Vec<usize>,
    next_element_id: usize,
    display_order: Vec<usize>,
    display_indices: Vec<usize>,
}

impl<Row, RowId: Clone + Eq + Hash> RowModel<Row, RowId> {
    pub(super) fn new(
        rows: Vec<Row>,
        row_id: impl Fn(&Row) -> RowId + 'static,
    ) -> Result<Self, DataTableError> {
        let source = CheckedRows::new(rows, &row_id)?;
        let order: Vec<_> = (0..source.rows.len()).collect();
        Ok(Self {
            source,
            row_id: Box::new(row_id),
            element_ids: order.clone(),
            next_element_id: order.len(),
            display_indices: order.clone(),
            display_order: order,
        })
    }

    pub(super) fn check(&self, rows: Vec<Row>) -> Result<CheckedRows<Row, RowId>, DataTableError> {
        CheckedRows::new(rows, &*self.row_id)
    }

    pub(super) fn replace(&mut self, checked: CheckedRows<Row, RowId>) {
        // A removed row must not recover its old GPUI state if its id returns.
        self.element_ids = checked
            .ids
            .iter()
            .map(|id| {
                if let Some(&index) = self.source.indices.get(id) {
                    self.element_ids[index]
                } else {
                    let element_id = self.next_element_id;
                    self.next_element_id += 1;
                    element_id
                }
            })
            .collect();
        self.source = checked;
        self.sort(None);
    }

    pub(super) fn sort(&mut self, sort: Option<(&Comparator<Row>, TableSortDirection)>) {
        let rows = &self.source.rows;
        self.display_order.clear();
        self.display_order.extend(0..rows.len());
        if let Some((compare, direction)) = sort {
            self.display_order.sort_by(|&left, &right| match direction {
                TableSortDirection::Ascending => compare(&rows[left], &rows[right]),
                TableSortDirection::Descending => compare(&rows[right], &rows[left]),
            });
        }
        self.display_indices.resize(rows.len(), 0);
        for (display, &source) in self.display_order.iter().enumerate() {
            self.display_indices[source] = display;
        }
    }

    pub(super) fn rows(&self) -> &[Row] {
        &self.source.rows
    }

    pub(super) fn len(&self) -> usize {
        self.source.rows.len()
    }

    pub(super) fn row_at(&self, display: usize) -> Option<RowRef<'_, Row, RowId>> {
        let &source_index = self.display_order.get(display)?;
        Some(RowRef {
            id: &self.source.ids[source_index],
            element_id: self.element_ids[source_index],
            source_index,
            row: &self.source.rows[source_index],
        })
    }

    pub(super) fn display_index(&self, id: &RowId) -> Option<usize> {
        let &source = self.source.indices.get(id)?;
        let display = self.display_indices[source];
        debug_assert_eq!(
            self.row_at(display).map(|row| row.source_index),
            Some(source)
        );
        Some(display)
    }

    pub(super) fn contains(&self, id: &RowId) -> bool {
        self.source.indices.contains_key(id)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = RowRef<'_, Row, RowId>> {
        (0..self.len()).map(|index| self.row_at(index).expect("valid display index"))
    }
}

impl<Row, RowId: Clone + Eq + Hash> RowOrder<RowId> for RowModel<Row, RowId> {
    fn index_of(&self, id: &RowId) -> Option<usize> {
        self.display_index(id)
    }

    fn id_at(&self, index: usize) -> Option<&RowId> {
        self.row_at(index).map(|row| row.id)
    }
}

#[cfg(test)]
mod tests;
