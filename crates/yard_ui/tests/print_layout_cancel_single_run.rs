//! YARD#45: cancellation must be polled inside one paragraph/run.

use std::cell::Cell;
use yard_ui::{
    RichText,
    print_layout::{PrintDocument, PrintOptions, layout_until},
};

#[test]
fn cancellation_is_polled_inside_a_single_large_shaping_run() {
    // No hard breaks or style boundaries: per-paragraph/per-run checks alone
    // cannot interrupt this work. Avoid a wall-clock race with a polling token.
    let rich = RichText::new().text("office affinity café e\u{301} ".repeat(512));
    let document = PrintDocument::from_rich_text(&rich);
    let polls = Cell::new(0);
    let result = layout_until(&document, PrintOptions::default(), &|| {
        let count = polls.get() + 1;
        polls.set(count);
        count >= 3
    });
    assert!(
        result.unwrap().is_none(),
        "layout must stop within the single run; polls={}",
        polls.get()
    );
    assert!(polls.get() >= 3);
}

#[test]
fn never_cancelled_chunked_shaping_preserves_text() {
    let text = "office affinity café e\u{301} ".repeat(64);
    let document = PrintDocument::from_rich_text(&RichText::new().text(text.clone()));
    let pages = layout_until(&document, PrintOptions::default(), &|| false)
        .unwrap()
        .unwrap();
    let rendered: String = pages
        .pages()
        .iter()
        .flat_map(|page| page.lines())
        .map(|line| line.text())
        .collect();
    // Wrapping drops boundary spaces; combining sequences and ligature text stay intact.
    assert_eq!(rendered.replace(' ', ""), text.replace(' ', ""));
}
