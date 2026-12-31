use std::collections::HashSet;

use gpui::Modifiers;

use super::{Gesture, Mode, RowOrder, RowSelection};

struct SliceOrder(Vec<Option<u64>>);

impl SliceOrder {
    fn ids(ids: &[u64]) -> Self {
        Self(ids.iter().copied().map(Some).collect())
    }
}

impl RowOrder<u64> for SliceOrder {
    fn index_of(&self, id: &u64) -> Option<usize> {
        self.0.iter().position(|entry| entry.as_ref() == Some(id))
    }

    fn id_at(&self, index: usize) -> Option<&u64> {
        self.0.get(index).and_then(Option::as_ref)
    }
}

fn set(ids: &[u64]) -> HashSet<u64> {
    ids.iter().copied().collect()
}

#[test]
fn mode_is_preserved() {
    for mode in [Mode::None, Mode::Single, Mode::Multiple] {
        let selection = RowSelection::<u64>::new(mode);
        assert_eq!(selection.mode(), mode);
        assert!(selection.selected().is_empty());
    }
}

#[test]
fn from_modifiers_prioritizes_shift_and_platform_toggle() {
    let none = Modifiers::default();
    let shift = Modifiers {
        shift: true,
        ..none
    };
    let platform_toggle = Modifiers {
        platform: cfg!(target_os = "macos"),
        control: !cfg!(target_os = "macos"),
        ..none
    };
    let other_toggle = Modifiers {
        platform: !cfg!(target_os = "macos"),
        control: cfg!(target_os = "macos"),
        ..none
    };
    let shift_and_toggle = Modifiers {
        shift: true,
        ..platform_toggle
    };
    let shift_and_other = Modifiers {
        shift: true,
        ..other_toggle
    };
    let alt = Modifiers { alt: true, ..none };

    assert_eq!(Gesture::from_modifiers(none), Gesture::Replace);
    assert_eq!(Gesture::from_modifiers(shift), Gesture::Extend);
    assert_eq!(Gesture::from_modifiers(platform_toggle), Gesture::Toggle);
    assert_eq!(Gesture::from_modifiers(shift_and_toggle), Gesture::Extend);
    assert_eq!(Gesture::from_modifiers(other_toggle), Gesture::Replace);
    assert_eq!(Gesture::from_modifiers(shift_and_other), Gesture::Extend);
    assert_eq!(Gesture::from_modifiers(alt), Gesture::Replace);
}

#[test]
fn mode_none_ignores_every_gesture_and_reports_false() {
    let order = SliceOrder::ids(&[1, 2, 3, 4]);
    let mut selection = RowSelection::new(Mode::None);

    for gesture in [Gesture::Replace, Gesture::Toggle, Gesture::Extend] {
        assert!(!selection.apply(gesture, 1, Some(0), &order));
        assert!(selection.selected().is_empty());
    }
    assert!(!selection.select_all([1, 2, 3]));
    assert!(selection.selected().is_empty());
    assert!(!selection.retain(|_| false));
    assert!(selection.selected().is_empty());
}

#[test]
fn mode_single_treats_every_gesture_as_replace() {
    let order = SliceOrder::ids(&[10, 20, 30, 40]);
    let mut selection = RowSelection::new(Mode::Single);

    assert!(selection.apply(Gesture::Replace, 0, None, &order));
    assert_eq!(selection.selected(), &set(&[10]));
    // Repeating the same selection reports false.
    assert!(!selection.apply(Gesture::Replace, 0, Some(0), &order));
    assert!(!selection.apply(Gesture::Toggle, 0, Some(0), &order));
    assert!(!selection.apply(Gesture::Extend, 0, Some(0), &order));

    assert!(selection.apply(Gesture::Extend, 2, Some(0), &order));
    assert_eq!(selection.selected(), &set(&[30]));

    assert!(selection.apply(Gesture::Toggle, 1, Some(2), &order));
    assert_eq!(selection.selected(), &set(&[20]));

    assert!(!selection.select_all([10, 20, 30, 40]));
    assert_eq!(selection.selected(), &set(&[20]));
}

#[test]
fn mode_multiple_replace_and_toggle_update_anchor_and_report_changes() {
    let order = SliceOrder::ids(&[1, 2, 3, 4, 5]);
    let mut selection = RowSelection::new(Mode::Multiple);

    assert!(selection.apply(Gesture::Replace, 1, None, &order));
    assert_eq!(selection.selected(), &set(&[2]));
    assert!(!selection.apply(Gesture::Replace, 1, Some(1), &order));

    assert!(selection.apply(Gesture::Toggle, 3, Some(1), &order));
    assert_eq!(selection.selected(), &set(&[2, 4]));
    // Anchor moved to index 3 (id 4).
    assert!(selection.apply(Gesture::Extend, 4, Some(1), &order));
    assert_eq!(selection.selected(), &set(&[4, 5]));

    // Replacing a multi-selection with one of its members reports true.
    assert!(selection.apply(Gesture::Replace, 3, Some(4), &order));
    assert_eq!(selection.selected(), &set(&[4]));

    // Toggling off always changes the set and moves the anchor to the toggled row.
    assert!(selection.apply(Gesture::Toggle, 3, Some(3), &order));
    assert!(selection.selected().is_empty());
    assert!(selection.apply(Gesture::Extend, 1, Some(4), &order));
    assert_eq!(selection.selected(), &set(&[2, 3, 4]));
}

#[test]
fn extend_works_in_both_directions_shrinks_turns_around_and_keeps_anchor() {
    let order = SliceOrder::ids(&[10, 20, 30, 40, 50]);
    let mut selection = RowSelection::new(Mode::Multiple);

    assert!(selection.apply(Gesture::Replace, 2, None, &order));
    assert_eq!(selection.selected(), &set(&[30]));

    // Forward extend.
    assert!(selection.apply(Gesture::Extend, 4, Some(2), &order));
    assert_eq!(selection.selected(), &set(&[30, 40, 50]));

    // Same range again reports false.
    assert!(!selection.apply(Gesture::Extend, 4, Some(4), &order));
    assert_eq!(selection.selected(), &set(&[30, 40, 50]));

    // Shrink back toward anchor (id 30).
    assert!(selection.apply(Gesture::Extend, 3, Some(4), &order));
    assert_eq!(selection.selected(), &set(&[30, 40]));

    // Turn around across the anchor to the earlier side.
    assert!(selection.apply(Gesture::Extend, 0, Some(3), &order));
    assert_eq!(selection.selected(), &set(&[10, 20, 30]));

    // Anchor is still id 30 across multiple extends.
    assert!(selection.apply(Gesture::Extend, 1, Some(0), &order));
    assert_eq!(selection.selected(), &set(&[20, 30]));

    assert!(selection.apply(Gesture::Extend, 2, Some(1), &order));
    assert_eq!(selection.selected(), &set(&[30]));

    assert!(!selection.apply(Gesture::Extend, 2, Some(2), &order));
}

#[test]
fn extend_reports_false_when_toggle_already_produced_the_same_range() {
    let order = SliceOrder::ids(&[1, 2, 3]);
    let mut selection = RowSelection::new(Mode::Multiple);

    assert!(selection.apply(Gesture::Replace, 0, None, &order));
    assert!(selection.apply(Gesture::Toggle, 1, Some(0), &order));
    assert_eq!(selection.selected(), &set(&[1, 2]));
    // Anchor is 1 (index 1); extending back to 0 produces {1, 2} again.
    assert!(!selection.apply(Gesture::Extend, 0, Some(1), &order));
    assert_eq!(selection.selected(), &set(&[1, 2]));
}

#[test]
fn extend_falls_back_to_active_then_target() {
    let order = SliceOrder::ids(&[1, 2, 3, 4]);

    let mut with_active = RowSelection::new(Mode::Multiple);
    assert!(with_active.apply(Gesture::Extend, 3, Some(1), &order));
    assert_eq!(with_active.selected(), &set(&[2, 3, 4]));
    // Subsequent extend keeps the fallen-back anchor (id 2).
    assert!(with_active.apply(Gesture::Extend, 0, Some(3), &order));
    assert_eq!(with_active.selected(), &set(&[1, 2]));

    let mut without_active = RowSelection::new(Mode::Multiple);
    assert!(without_active.apply(Gesture::Extend, 2, None, &order));
    assert_eq!(without_active.selected(), &set(&[3]));
    // Subsequent extend keeps the fallen-back anchor (id 3).
    assert!(without_active.apply(Gesture::Extend, 0, None, &order));
    assert_eq!(without_active.selected(), &set(&[1, 2, 3]));
}

#[test]
fn extend_ignores_anchor_that_is_no_longer_shown() {
    let full = SliceOrder::ids(&[1, 2, 3, 4]);
    let reduced = SliceOrder::ids(&[1, 3, 4]);
    let mut selection = RowSelection::new(Mode::Multiple);

    assert!(selection.apply(Gesture::Replace, 1, None, &full));
    assert_eq!(selection.selected(), &set(&[2]));

    // Anchor 2 is absent from `reduced`; active (index 0 -> id 1) becomes the new anchor.
    assert!(selection.apply(Gesture::Extend, 2, Some(0), &reduced));
    assert_eq!(selection.selected(), &set(&[1, 3, 4]));

    // Without active either, target alone becomes the anchor.
    let mut no_active = RowSelection::new(Mode::Multiple);
    assert!(no_active.apply(Gesture::Replace, 1, None, &full));
    assert!(no_active.apply(Gesture::Extend, 2, None, &reduced));
    assert_eq!(no_active.selected(), &set(&[4]));
}

#[test]
fn rows_without_id_are_skipped_in_ranges_and_ignored_as_targets() {
    let order = SliceOrder(vec![Some(1), None, Some(2), None, Some(3)]);
    let mut selection = RowSelection::new(Mode::Multiple);

    assert!(selection.apply(Gesture::Replace, 0, None, &order));
    assert_eq!(selection.selected(), &set(&[1]));

    // Target without id changes nothing in any gesture and leaves anchor intact.
    for gesture in [Gesture::Replace, Gesture::Toggle, Gesture::Extend] {
        assert!(!selection.apply(gesture, 1, Some(0), &order));
        assert_eq!(selection.selected(), &set(&[1]));
    }
    // Out-of-bounds target also has no id.
    assert!(!selection.apply(Gesture::Replace, 99, Some(0), &order));
    assert_eq!(selection.selected(), &set(&[1]));

    // Extend skips None rows inside the range, pivoting on preserved anchor id 1.
    assert!(selection.apply(Gesture::Extend, 4, Some(0), &order));
    assert_eq!(selection.selected(), &set(&[1, 2, 3]));
    assert!(!selection.apply(Gesture::Extend, 4, Some(4), &order));

    // Extending backward also skips None rows.
    assert!(selection.apply(Gesture::Extend, 2, Some(4), &order));
    assert_eq!(selection.selected(), &set(&[1, 2]));
}

#[test]
fn select_all_replaces_selection_only_in_multiple_mode() {
    let mut empty = RowSelection::<u64>::new(Mode::Multiple);
    assert!(!empty.select_all([]));

    let mut selection = RowSelection::new(Mode::Multiple);
    assert!(selection.select_all([1, 2, 2, 3]));
    assert_eq!(selection.selected(), &set(&[1, 2, 3]));
    assert!(!selection.select_all([3, 1, 2]));
    // Replaces with a different set even when an earlier id is absent.
    assert!(selection.select_all([2, 4]));
    assert_eq!(selection.selected(), &set(&[2, 4]));
    assert!(selection.select_all([]));
    assert!(selection.selected().is_empty());

    let mut single = RowSelection::new(Mode::Single);
    assert!(!single.select_all([1, 2]));
    assert!(single.selected().is_empty());
}

#[test]
fn retain_drops_selected_ids_or_anchor_alone_or_nothing() {
    let order = SliceOrder::ids(&[1, 2, 3, 4]);

    // Keeping everything reports false and preserves selection and anchor.
    let mut selection = RowSelection::new(Mode::Multiple);
    assert!(selection.apply(Gesture::Replace, 1, None, &order));
    assert!(!selection.retain(|&id| id <= 4));
    assert_eq!(selection.selected(), &set(&[2]));
    assert!(selection.apply(Gesture::Extend, 3, Some(0), &order));
    assert_eq!(selection.selected(), &set(&[2, 3, 4]));

    // Dropping a selected id returns true and drops the anchor too when it matches.
    assert!(selection.retain(|&id| id != 2));
    assert_eq!(selection.selected(), &set(&[3, 4]));
    // Anchor 2 was dropped even though it is still present in `order`; {3, 4} is unchanged.
    assert!(!selection.apply(Gesture::Extend, 3, Some(2), &order));
    assert_eq!(selection.selected(), &set(&[3, 4]));

    // Dropping an unselected anchor returns false, yet forgets the anchor.
    let mut anchor_only = RowSelection::new(Mode::Multiple);
    assert!(anchor_only.apply(Gesture::Replace, 0, None, &order)); // anchor = 1
    assert!(anchor_only.apply(Gesture::Toggle, 0, Some(0), &order)); // selected = {}, anchor = 1
    assert!(!anchor_only.retain(|&id| id != 1));
    assert!(anchor_only.selected().is_empty());
    // Active is index 2 (id 3); if anchor 1 had stayed, {1, 2, 3, 4} would be selected.
    assert!(anchor_only.apply(Gesture::Extend, 3, Some(2), &order));
    assert_eq!(anchor_only.selected(), &set(&[3, 4]));
}

#[test]
fn extend_uses_the_current_order_when_rows_are_reordered() {
    let first_order = SliceOrder::ids(&[1, 2, 3, 4]);
    let reordered = SliceOrder::ids(&[4, 2, 3, 1]);
    let mut selection = RowSelection::new(Mode::Multiple);

    assert!(selection.apply(Gesture::Replace, 1, None, &first_order)); // anchor = 2
    assert_eq!(selection.selected(), &set(&[2]));

    // In `reordered`, id 2 is at index 1 and id 1 is at index 3.
    assert!(selection.apply(Gesture::Extend, 3, Some(1), &reordered));
    assert_eq!(selection.selected(), &set(&[2, 3, 1]));

    // Extending to index 0 (id 4) turns around anchor id 2.
    assert!(selection.apply(Gesture::Extend, 0, Some(3), &reordered));
    assert_eq!(selection.selected(), &set(&[4, 2]));
}
