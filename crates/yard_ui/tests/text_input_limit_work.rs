#[allow(dead_code)]
#[path = "support/form_text.rs"]
mod support;

use gpui::TestAppContext;
use support::{Editor, PRIMARY};
use unicode_segmentation::UnicodeSegmentation;
use yard_ui::TextInput;

#[gpui::test]
fn long_paste_at_and_below_capacity_uses_linear_grapheme_work(cx: &mut TestAppContext) {
    const LIMIT: usize = 100_000;
    let mut editor = Editor::open(cx, |window, cx| {
        TextInput::new(window, cx).max_length(LIMIT)
    });
    editor.focus();

    let full = "a".repeat(LIMIT);
    let rejected = "b".repeat(LIMIT);
    let half_full = "a".repeat(LIMIT / 2);
    let half_ascii = "b".repeat(LIMIT / 2);
    let retained = format!("{}e\u{301}", "b".repeat(LIMIT / 2 - 1));
    let partial = format!("{retained}👩🏽‍💻{}", "z".repeat(LIMIT / 2 - 1));
    assert_eq!(partial.graphemes(true).count(), LIMIT);
    for (initial, paste, kept) in [
        (full.as_str(), rejected.as_str(), ""),
        (half_full.as_str(), rejected.as_str(), half_ascii.as_str()),
        (half_full.as_str(), partial.as_str(), retained.as_str()),
    ] {
        editor.set_text(initial);
        if cfg!(target_os = "macos") {
            editor.keys(&format!("{PRIMARY}-left"));
        } else {
            editor.keys("home");
        }
        assert_eq!(editor.selection(), 0..0);
        // The counter covers segmentation of the candidate and every attempted cut.
        let before = editor.read(TextInput::limit_grapheme_bytes_scanned);
        editor.paste(paste);
        let scanned = editor.read(TextInput::limit_grapheme_bytes_scanned) - before;
        let budget = 16 * (initial.len() + paste.len());
        assert!(
            scanned > 0 && scanned <= budget,
            "scanned {scanned} bytes with budget {budget}"
        );
        assert_eq!(editor.text(), format!("{kept}{initial}"));
    }
}
