//! Acceptance tests for step 2 of `data-migrations`: the `Format` constants
//! for all six saved JSON files and their invariants.

use std::collections::BTreeSet;

#[test]
fn each_format_starts_at_version_one_with_no_steps() {
    assert_eq!(yard_layout::SAVED_FORMAT.current, 1);
    assert!(yard_layout::SAVED_FORMAT.steps.is_empty());

    assert_eq!(yard_state::STATE_FORMAT.current, 1);
    assert!(yard_state::STATE_FORMAT.steps.is_empty());

    assert_eq!(yard_state::STORE_FORMAT.current, 1);
    assert!(yard_state::STORE_FORMAT.steps.is_empty());

    assert_eq!(yard_shell::SESSION_FORMAT.current, 1);
    assert!(yard_shell::SESSION_FORMAT.steps.is_empty());

    assert_eq!(yard_shell::WINDOW_FORMAT.current, 1);
    assert!(yard_shell::WINDOW_FORMAT.steps.is_empty());
}

#[test]
fn session_format_version_matches_layout_saved_format() {
    assert_eq!(
        yard_shell::SESSION_FORMAT.current,
        yard_layout::SAVED_FORMAT.current,
        "session.json embeds layout operations without a version of their own, so its version must move with yard_layout::SAVED_FORMAT",
    );
}

#[test]
fn every_workspace_format_keeps_the_step_count_invariant() {
    let formats = [
        &yard_layout::SAVED_FORMAT,
        &yard_state::STATE_FORMAT,
        &yard_state::STORE_FORMAT,
        &yard_shell::SESSION_FORMAT,
        &yard_shell::WINDOW_FORMAT,
    ];

    let mut names = BTreeSet::new();
    for format in formats {
        assert!(
            format.current >= 1,
            "format {:?} must have current >= 1, got {}",
            format.name,
            format.current,
        );
        assert_eq!(
            format.steps.len() as u64,
            format.current - 1,
            "format {:?} breaks the invariant steps.len() == current - 1",
            format.name,
        );
        assert!(
            !format.name.is_empty(),
            "every format must have a non-empty log name",
        );
        assert!(
            !format.name.contains('/') && !format.name.contains('\\'),
            "format name {:?} must be a slug, not a path",
            format.name,
        );
        assert!(
            names.insert(format.name),
            "duplicate format name {:?}",
            format.name,
        );
    }
}
