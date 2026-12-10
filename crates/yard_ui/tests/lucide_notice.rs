//! Contract check for `crates/yard_ui/assets/lucide/NOTICE` (#64 part A,
//! "Licence" in `docs/src/development/icon-set.md`): it names Lucide, the
//! release `1.89.0`, its full commit, and the conversion, and copies Lucide's
//! `LICENSE` in full: the ISC licence and Feather's MIT licence.
//!
//! Assumed seams: the notice records the commit as the 40-hex
//! `e284334dbe0a2d4ec1d6656f829b9c86355b9d8a`, describes the conversion with
//! `16x16` (or `16×16`) and `scale(.6)`, and keeps the licence text verbatim
//! (checked after collapsing whitespace, since upstream wraps its lines).

use std::{fs, path::Path};

const LUCIDE_COMMIT: &str = "e284334dbe0a2d4ec1d6656f829b9c86355b9d8a";

fn notice() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/lucide/NOTICE");
    let text = fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn assert_contains_all(text: &str, what: &str, phrases: &[&str]) {
    let missing: Vec<_> = phrases
        .iter()
        .filter(|phrase| !text.contains(**phrase))
        .collect();
    assert!(missing.is_empty(), "NOTICE lacks {what}: {missing:?}");
}

#[test]
fn notice_names_lucide_the_release_the_commit_and_the_conversion() {
    let text = notice();
    assert_contains_all(
        &text,
        "the source",
        &["Lucide", "https://github.com/lucide-icons/lucide", "1.89.0"],
    );
    assert!(
        text.split(|c: char| !c.is_ascii_hexdigit())
            .any(|part| part == LUCIDE_COMMIT),
        "NOTICE records the full 40-hex commit {LUCIDE_COMMIT}"
    );
    assert!(
        text.contains("16x16") || text.contains("16×16"),
        "NOTICE describes the conversion to the 16x16 grid"
    );
    assert!(
        text.contains("scale(.6)"),
        "NOTICE describes the conversion's scale(.6)"
    );
}

#[test]
fn notice_carries_lucides_isc_licence() {
    assert_contains_all(
        &notice(),
        "the ISC licence",
        &[
            "ISC License",
            "Lucide Icons and Contributors",
            "Permission to use, copy, modify, and/or distribute this software for any purpose with or without fee is hereby granted, provided that the above copyright notice and this permission notice appear in all copies.",
            "THE SOFTWARE IS PROVIDED \"AS IS\" AND THE AUTHOR DISCLAIMS ALL WARRANTIES",
        ],
    );
}

#[test]
fn notice_carries_feathers_mit_licence_and_its_icon_list() {
    assert_contains_all(
        &notice(),
        "Feather's MIT licence",
        &[
            "Feather",
            "airplay",
            "zoom-out",
            "The MIT License (MIT)",
            "Cole Bemis",
            "Permission is hereby granted, free of charge",
            "The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.",
            "THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND",
        ],
    );
}
