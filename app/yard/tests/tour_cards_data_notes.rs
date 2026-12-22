#![cfg(feature = "dev")]

//! The data tour's notes as a screen reader gets them (YARD#210).
//!
//! The tour draws each note, but a `Label` publishes an accessibility node
//! only when it has an id. Every note in the list must be published as a
//! `Label` node named by its text, under the notes list, with a node id that
//! stays the same when the note is marked done.
//!
//! Two captures of the drawn frame are read, since a headless window cannot
//! activate AccessKit: the nodes `yard_ui` hands to GPUI
//! (`debug_production_a11y_snapshot`), and the drawn text nodes with their
//! element paths (`debug_text_a11y_nodes`), which say where a node sits.

mod tour_cards_support;

use gpui::{
    AnyWindowHandle, Context, ElementId, GlobalElementId, InteractiveElement, IntoElement,
    ParentElement, Render, VisualTestContext, Window,
    accesskit::{NodeId, Role},
};
use std::{
    collections::HashSet,
    hash::{Hash, Hasher},
    thread,
    time::Duration,
};
use tour_cards_support::{BootedTour, driver, lock_tests, window_bars_support::click};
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
    tour.visual().update(yard_ui::debug_enable_production_a11y);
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

/// The AccessKit node id GPUI gives an element: the cached hash of its path,
/// which is all a `GlobalElementId` writes when it is hashed.
fn node_id(id: &GlobalElementId) -> NodeId {
    #[derive(Default)]
    struct PathHash(u64);
    impl Hasher for PathHash {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, _: &[u8]) {
            unreachable!("GPUI hashes its cached u64")
        }
        fn write_u64(&mut self, value: u64) {
            self.0 = value;
        }
    }
    let mut hash = PathHash::default();
    id.hash(&mut hash);
    NodeId(hash.finish())
}

/// The notes the drawn frame publishes: the `Label` nodes under the notes
/// list, in list order. Each must also be in what `yard_ui` hands to GPUI,
/// with the same name, and in the same order.
fn published_notes(tour: &mut BootedTour) -> Vec<PublishedNote> {
    published_notes_in(&mut tour.visual())
}

fn published_notes_in(visual: &mut VisualTestContext) -> Vec<PublishedNote> {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
    let (text_nodes, published) = visual.update(|window, cx| {
        (
            yard_ui::debug_text_a11y_nodes(window),
            yard_ui::debug_production_a11y_snapshot(window, cx),
        )
    });

    let mut ids = HashSet::new();
    let duplicates: Vec<_> = text_nodes
        .iter()
        .filter(|node| !ids.insert(node.id.clone()))
        .collect();
    assert!(
        duplicates.is_empty(),
        "two text accessibility nodes share an id: {duplicates:#?}"
    );

    let notes: Vec<PublishedNote> = text_nodes
        .iter()
        .filter(|node| {
            node.role == Role::Label
                && node
                    .id
                    .iter()
                    .any(|id| *id == ElementId::Name(NOTES_LIST.into()))
        })
        .map(|node| (node_id(&node.id), node.text.to_string()))
        .collect();

    let handed_to_gpui: Vec<PublishedNote> = published
        .nodes
        .iter()
        .filter(|(id, node)| node.role() == Role::Label && notes.iter().any(|(note, _)| note == id))
        .map(|(id, node)| (*id, node.label().unwrap_or_default().to_owned()))
        .collect();
    assert_eq!(
        handed_to_gpui, notes,
        "every note under the notes list must be handed to GPUI as a Label node named by its text, in list order"
    );
    notes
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
    assert!(
        published_notes(&mut tour).is_empty(),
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
                v_flex().id(NOTES_LIST).children(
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
    visual.update(yard_ui::debug_enable_production_a11y);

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
