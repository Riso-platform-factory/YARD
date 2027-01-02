#![cfg(feature = "dev")]

//! The data tour publishes its notes as named Label children of the Notes Group.
//! These tests read GPUI's drawn tree in child order and verify that changing
//! a note's text preserves its node id, including in the keyed-list fixture.

mod tour_cards_support;

use gpui::{
    AnyWindowHandle, Context, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, VisualTestContext, Window,
    accesskit::{NodeId, Role},
};
use std::{thread, time::Duration};
use tour_cards_support::{BootedTour, a11y, driver, lock_tests, window_bars_support::click};
use yard_ui::{Label, v_flex};

const TOUR: &str = "data_tour";
const ADD: &str = "data-tour-add";
const DONE: &str = "data-tour-done";
const CARD: &str = "data-tour-card";
/// The element id of the notes list in `examples/data_tour`.
const NOTES_LIST: &str = "data-tour-notes";

/// A note as the accessibility tree publishes it: its node id and its name.
type PublishedNote = (NodeId, String);

fn boot() -> BootedTour {
    let mut tour = BootedTour::open_custom(
        &[
            ("data_peer", data_tour::peer),
            ("data_tour", data_tour::init),
        ],
        Some(("DATA_TOUR", "on")),
        &[],
        16.,
        1400.,
        1600.,
    );
    // The database worker is a real thread: wait for the first load.
    tour.cx.executor().allow_parking();
    wait_until_drawn(&mut tour, |lines| lines.iter().any(|line| line == "ok"));
    tour.redraw();
    tour
}

/// Draws until `ready` holds for the drawn lines of text, and returns them.
fn wait_until_drawn(tour: &mut BootedTour, ready: impl Fn(&[String]) -> bool) -> Vec<String> {
    for _ in 0..400 {
        let lines = tour.shaped_lines();
        if ready(&lines) {
            return lines;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!(
        "the data tour did not draw what the step waits for; it draws {:?}",
        tour.shaped_lines()
    );
}

/// Presses a button of the card and waits until the card draws `note`: the
/// request has then finished, and the buttons are enabled again.
fn press_and_wait_for(tour: &mut BootedTour, button: &'static str, note: &str) {
    click(&mut tour.visual(), button);
    wait_until_drawn(tour, |lines| lines.iter().any(|line| line == note));
}

/// The tour's first case: Load (at boot), Add, Add.
fn load_add_add(tour: &mut BootedTour) {
    press_and_wait_for(tour, ADD, "Note 1 (not done)");
    press_and_wait_for(tour, ADD, "Note 2 (not done)");
}

/// The Label children of the named notes group, in the drawn child order.
fn published_notes(tour: &mut BootedTour) -> Vec<PublishedNote> {
    published_notes_in(&mut tour.visual())
}

fn published_notes_in(visual: &mut VisualTestContext) -> Vec<PublishedNote> {
    let tree = a11y::draw_tree(visual);
    let groups: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Group && node.label() == Some("Notes"))
        .collect();
    assert_eq!(groups.len(), 1, "one Notes group in the drawn tree");
    groups[0]
        .1
        .children()
        .iter()
        .map(|id| {
            let node = a11y::node(&tree, *id);
            assert_eq!(node.role(), Role::Label, "each note is a Label child");
            (
                *id,
                node.label()
                    .expect("note text is its accessible name")
                    .to_owned(),
            )
        })
        .collect()
}

fn names(notes: &[PublishedNote]) -> Vec<&str> {
    notes.iter().map(|(_, name)| name.as_str()).collect()
}

/// The drawn lines that are notes, in the order they are drawn.
fn drawn_notes(tour: &mut BootedTour) -> Vec<String> {
    tour.shaped_lines()
        .into_iter()
        .filter(|line| line.starts_with("Note "))
        .collect()
}

#[test]
fn notes_are_published_as_two_distinct_labels_in_list_order_after_load_add_add() {
    let _lock = lock_tests();
    let mut tour = boot();
    load_add_add(&mut tour);

    let notes = published_notes(&mut tour);
    assert_eq!(
        names(&notes),
        ["Note 1 (not done)", "Note 2 (not done)"],
        "after Load, Add, Add the accessibility tree must hold one Label per note under the notes list, \
         in list order; the card draws {:?}",
        drawn_notes(&mut tour)
    );
    assert_ne!(
        notes[0].0, notes[1].0,
        "the two notes must be two nodes with their own ids"
    );
}

#[test]
fn mark_done_renames_the_first_note_and_keeps_both_node_ids() {
    let _lock = lock_tests();
    let mut tour = boot();
    load_add_add(&mut tour);
    let before = published_notes(&mut tour);

    press_and_wait_for(&mut tour, DONE, "Note 1 (done)");
    let after = published_notes(&mut tour);
    assert_eq!(
        names(&after),
        ["Note 1 (done)", "Note 2 (not done)"],
        "after Mark done the first note must be published as `Note 1 (done)`; the card draws {:?}",
        drawn_notes(&mut tour)
    );
    assert_eq!(
        names(&before),
        ["Note 1 (not done)", "Note 2 (not done)"],
        "before Mark done both notes are published as not done"
    );
    assert_eq!(
        after[0].0, before[0].0,
        "the note marked done must keep its node id: a screen reader hears a name change, not a new node"
    );
    assert_eq!(
        after[1].0, before[1].0,
        "the note that did not change must keep its node id"
    );
}

#[test]
fn reopened_tour_publishes_the_same_notes_from_the_same_database() {
    let _lock = lock_tests();
    let mut tour = boot();
    load_add_add(&mut tour);
    press_and_wait_for(&mut tour, DONE, "Note 1 (done)");

    // Close the tour's page and open it again: a new card loads the notes
    // from the same database file.
    let window: AnyWindowHandle = tour.app.window().into();
    driver::close_page(window, &mut tour.cx, TOUR);
    tour.redraw();
    assert!(
        tour.visual().debug_bounds(CARD).is_none(),
        "setup: the closed page draws no card"
    );
    let closed = a11y::draw_tree(&mut tour.visual());
    assert!(
        closed
            .nodes
            .iter()
            .all(|(_, node)| node.role() != Role::Label
                || !node.label().is_some_and(|label| label.starts_with("Note "))),
        "a closed page publishes no note"
    );
    driver::open_page(window, &mut tour.cx, TOUR);
    wait_until_drawn(&mut tour, |lines| {
        lines.iter().any(|line| line == "Note 2 (not done)")
    });

    let notes = published_notes(&mut tour);
    assert_eq!(
        names(&notes),
        ["Note 1 (done)", "Note 2 (not done)"],
        "the reopened tour must publish the notes it loads, with their saved states; the card draws {:?}",
        drawn_notes(&mut tour)
    );
    assert_ne!(notes[0].0, notes[1].0);
}

#[test]
fn notes_are_drawn_once_each_in_list_order_through_add_done_and_reopen() {
    let _lock = lock_tests();
    let mut tour = boot();
    assert_eq!(
        drawn_notes(&mut tour),
        Vec::<String>::new(),
        "a new database has no notes"
    );

    load_add_add(&mut tour);
    assert_eq!(
        drawn_notes(&mut tour),
        ["Note 1 (not done)", "Note 2 (not done)"]
    );

    press_and_wait_for(&mut tour, DONE, "Note 1 (done)");
    assert_eq!(
        drawn_notes(&mut tour),
        ["Note 1 (done)", "Note 2 (not done)"]
    );

    let window: AnyWindowHandle = tour.app.window().into();
    driver::close_page(window, &mut tour.cx, TOUR);
    tour.redraw();
    assert_eq!(drawn_notes(&mut tour), Vec::<String>::new());
    driver::open_page(window, &mut tour.cx, TOUR);
    wait_until_drawn(&mut tour, |lines| {
        lines.iter().any(|line| line == "Note 2 (not done)")
    });
    assert_eq!(
        drawn_notes(&mut tour),
        ["Note 1 (done)", "Note 2 (not done)"]
    );
}

/// A list like the tour's, whose notes have ids from their keys.
struct KeyedNotes {
    notes: Vec<(u64, &'static str)>,
}

impl Render for KeyedNotes {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .child(Label::new("Notes").id("heading"))
            .child(Label::new("Note 0 (no id)"))
            .child(
                v_flex()
                    .id(NOTES_LIST)
                    .role(Role::Group)
                    .aria_label("Notes")
                    .children(
                        self.notes
                            .iter()
                            .map(|(key, text)| Label::new(*text).id(("note", *key))),
                    ),
            )
    }
}

#[test]
fn the_reader_finds_labels_with_ids_under_the_notes_list_and_their_ids_follow_their_keys() {
    // What `published_notes` reads, on a view that does what the tour must do.
    let _lock = lock_tests();
    let mut tour = boot();
    let window = tour.cx.add_window(|_, _| KeyedNotes {
        notes: vec![(1, "Note 1 (not done)"), (2, "Note 2 (not done)")],
    });
    let mut visual = VisualTestContext::from_window(window.into(), &tour.cx);
    visual.simulate_accessibility_activation();

    let before = published_notes_in(&mut visual);
    assert_eq!(
        names(&before),
        ["Note 1 (not done)", "Note 2 (not done)"],
        "labels with ids under the list are read; a label with no id and one outside the list are not"
    );
    assert_ne!(before[0].0, before[1].0);

    window
        .update(&mut tour.cx, |view, _, cx| {
            view.notes[0].1 = "Note 1 (done)";
            cx.notify();
        })
        .unwrap();
    let after = published_notes_in(&mut visual);
    assert_eq!(names(&after), ["Note 1 (done)", "Note 2 (not done)"]);
    assert_eq!(
        (after[0].0, after[1].0),
        (before[0].0, before[1].0),
        "an id from the note's key does not change with its text"
    );
}
