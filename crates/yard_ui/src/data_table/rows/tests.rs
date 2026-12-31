use std::collections::HashSet;

use super::{DataTableError, RowModel, TableSortDirection};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    id: u64,
    group: u32,
}

fn item(id: u64, group: u32) -> Item {
    Item { id, group }
}

fn by_group(left: &Item, right: &Item) -> std::cmp::Ordering {
    left.group.cmp(&right.group)
}

fn display_ids(model: &RowModel<Item, u64>) -> Vec<u64> {
    model.iter().map(|row| *row.id).collect()
}

fn assert_inverses(model: &RowModel<Item, u64>) {
    assert_eq!(model.len(), model.rows().len());
    assert_eq!(model.row_at(model.len()).map(|row| *row.id), None);
    let iterated: Vec<_> = model
        .iter()
        .map(|row| (*row.id, row.element_id, row.source_index, row.row.clone()))
        .collect();
    assert_eq!(iterated.len(), model.len());
    for (display, (id, element_id, source_index, row)) in iterated.into_iter().enumerate() {
        let fetched = model.row_at(display).expect("valid display row");
        assert_eq!(*fetched.id, id);
        assert_eq!(fetched.element_id, element_id);
        assert_eq!(fetched.source_index, source_index);
        assert_eq!(*fetched.row, row);
        assert_eq!(model.display_index(&id), Some(display));
        assert_eq!(model.rows()[source_index], row);
        assert!(model.contains(&id));
    }
}

#[test]
fn duplicate_ids_are_refused_by_new_and_check_without_changing_state() {
    assert!(matches!(
        RowModel::new(vec![item(1, 1), item(2, 2), item(1, 3)], |row| row.id),
        Err(DataTableError::DuplicateRowId)
    ));

    let model = RowModel::new(vec![item(1, 10), item(2, 20), item(3, 30)], |row| row.id).unwrap();
    let before: Vec<_> = model
        .iter()
        .map(|row| (*row.id, row.element_id, row.source_index, row.row.clone()))
        .collect();
    let before_rows = model.rows().to_vec();

    assert!(matches!(
        model.check(vec![item(2, 1), item(3, 2), item(2, 3)]),
        Err(DataTableError::DuplicateRowId)
    ));

    assert_eq!(model.rows(), before_rows.as_slice());
    let after: Vec<_> = model
        .iter()
        .map(|row| (*row.id, row.element_id, row.source_index, row.row.clone()))
        .collect();
    assert_eq!(after, before);
    assert_inverses(&model);
}

#[test]
fn sort_handles_ascending_descending_none_and_keeps_ties_in_application_order() {
    let data = vec![item(1, 2), item(2, 1), item(3, 2), item(4, 1), item(5, 3)];
    let mut model = RowModel::new(data.clone(), |row| row.id).unwrap();
    let initial_elements: Vec<_> = model.iter().map(|row| (*row.id, row.element_id)).collect();

    assert_eq!(display_ids(&model), [1, 2, 3, 4, 5]);
    assert_inverses(&model);

    // Ascending keeps equal values in application order: (2, 4) for 1, (1, 3) for 2.
    model.sort(Some((&by_group, TableSortDirection::Ascending)));
    assert_eq!(display_ids(&model), [2, 4, 1, 3, 5]);
    assert_eq!(model.rows(), data.as_slice());
    assert_inverses(&model);

    // Descending swaps comparison args in `apply_sort`, so equal values still keep application order.
    model.sort(Some((&by_group, TableSortDirection::Descending)));
    assert_eq!(display_ids(&model), [5, 1, 3, 2, 4]);
    assert_eq!(model.rows(), data.as_slice());
    assert_inverses(&model);

    // Sorting never changes row element ids.
    for (id, element_id) in initial_elements {
        let display = model.display_index(&id).unwrap();
        assert_eq!(model.row_at(display).unwrap().element_id, element_id);
    }

    // No sort restores the application's order.
    model.sort(None);
    assert_eq!(display_ids(&model), [1, 2, 3, 4, 5]);
    assert_inverses(&model);
}

#[test]
fn replace_preserves_inverses_and_gives_returning_ids_new_element_ids() {
    let mut model =
        RowModel::new(vec![item(1, 30), item(2, 10), item(3, 20)], |row| row.id).unwrap();
    let e1 = model
        .row_at(model.display_index(&1).unwrap())
        .unwrap()
        .element_id;
    let e2 = model
        .row_at(model.display_index(&2).unwrap())
        .unwrap()
        .element_id;
    let e3 = model
        .row_at(model.display_index(&3).unwrap())
        .unwrap()
        .element_id;
    assert_eq!(HashSet::from([e1, e2, e3]).len(), 3);

    model.sort(Some((&by_group, TableSortDirection::Ascending)));
    assert_eq!(display_ids(&model), [2, 3, 1]);
    assert_inverses(&model);

    // Remove 2, reorder 3 and 1, add 4.
    let checked = model
        .check(vec![item(3, 25), item(4, 5), item(1, 15)])
        .unwrap();
    model.replace(checked);
    assert!(!model.contains(&2));
    assert_eq!(model.display_index(&2), None);
    assert_inverses(&model);

    let r1 = model.row_at(model.display_index(&1).unwrap()).unwrap();
    let r3 = model.row_at(model.display_index(&3).unwrap()).unwrap();
    let r4 = model.row_at(model.display_index(&4).unwrap()).unwrap();
    assert_eq!(r1.element_id, e1);
    assert_eq!(r3.element_id, e3);
    assert!(!HashSet::from([e1, e2, e3]).contains(&r4.element_id));
    let e4 = r4.element_id;

    // Bring 2 back: it must receive a fresh element id, different from its previous one.
    let checked = model
        .check(vec![item(1, 15), item(2, 10), item(3, 25), item(4, 5)])
        .unwrap();
    model.replace(checked);
    assert_inverses(&model);

    let e2_again = model
        .row_at(model.display_index(&2).unwrap())
        .unwrap()
        .element_id;
    assert!(!HashSet::from([e1, e2, e3, e4]).contains(&e2_again));
    assert_eq!(
        model
            .row_at(model.display_index(&1).unwrap())
            .unwrap()
            .element_id,
        e1
    );
    assert_eq!(
        model
            .row_at(model.display_index(&3).unwrap())
            .unwrap()
            .element_id,
        e3
    );
    assert_eq!(
        model
            .row_at(model.display_index(&4).unwrap())
            .unwrap()
            .element_id,
        e4
    );
}

#[test]
fn empty_model_reports_empty_and_survives_sort_and_replace() {
    let mut model = RowModel::new(Vec::<Item>::new(), |row| row.id).unwrap();
    assert_eq!(model.len(), 0);
    assert!(model.rows().is_empty());
    assert!(model.row_at(0).is_none());
    assert_eq!(model.display_index(&1), None);
    assert!(!model.contains(&1));
    assert_eq!(model.iter().count(), 0);

    model.sort(Some((&by_group, TableSortDirection::Ascending)));
    assert_eq!(model.len(), 0);
    model.sort(None);
    assert_eq!(model.len(), 0);

    let checked = model.check(vec![item(7, 1), item(8, 2)]).unwrap();
    model.replace(checked);
    assert_eq!(display_ids(&model), [7, 8]);
    assert_inverses(&model);
    let e7 = model.row_at(0).unwrap().element_id;

    let checked = model.check(vec![]).unwrap();
    model.replace(checked);
    assert_eq!(model.len(), 0);
    assert!(!model.contains(&7));

    let checked = model.check(vec![item(7, 1)]).unwrap();
    model.replace(checked);
    assert_ne!(model.row_at(0).unwrap().element_id, e7);
}
