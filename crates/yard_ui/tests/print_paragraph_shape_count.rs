//! Assumed seam: returns the actual number of paragraph shaping passes from
//! production layout, including speculative candidate shapes; no footer count.
use yard_ui::{
    RichText,
    print_layout::{PrintDocument, PrintOptions, layout_with_shape_count_for_tests},
};

#[test]
fn wrapped_paragraphs_are_shaped_once_each() {
    let text = [
        "Latin words wrap onto several lines. ".repeat(5),
        "Tie\u{302}\u{301}ng Vie\u{302}\u{323}t ca\u{301}c da\u{302}\u{301}u. ".repeat(5),
        "office affinity efficient ".repeat(5),
    ]
    .join("\n");
    let doc = PrintDocument::from_rich_text(&RichText::new().text(text));
    let (pages, shapes) =
        layout_with_shape_count_for_tests(&doc, PrintOptions::default(), 150.0, 800.0, 20.0)
            .unwrap();
    assert!(
        pages
            .pages()
            .iter()
            .map(|page| page.lines().len())
            .sum::<usize>()
            > 3
    );
    // This document took 203 shaping passes before batching and takes 48 now.
    assert!(
        shapes <= 60,
        "paragraph batching must keep shaping passes at most 60, got {shapes}"
    );
}
