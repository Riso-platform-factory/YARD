#![cfg(feature = "dev")]
#[path = "tour_tabs_support/expected.rs"]
mod expected;
use expected::EXPECTED;
use std::collections::BTreeSet;
use yard::dev::tours::{TourKind, catalog};

#[test]
fn catalog_covers_every_tour_and_only_tours_with_readme_cases() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let crates: BTreeSet<_> = std::fs::read_dir(root)
        .unwrap()
        .map(|p| p.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with("_tour"))
        .collect();
    let expected: BTreeSet<_> = EXPECTED.iter().map(|e| e.name.to_owned()).collect();
    assert_eq!(
        crates, expected,
        "the independent acceptance fixture must cover every tour crate"
    );
    let actual: BTreeSet<_> = catalog().iter().map(|e| e.name.to_owned()).collect();
    assert_eq!(
        actual, expected,
        "catalog omits a tour or includes a tool/fixture"
    );
    assert_eq!(catalog().len(), actual.len(), "duplicate catalog entry");
    for expected in EXPECTED {
        let actual = catalog().iter().find(|e| e.name == expected.name).unwrap();
        assert_eq!(actual.page_id, format!("tour:{}", expected.name));
        assert_eq!(actual.group, expected.group, "{} group", expected.name);
        assert_eq!(actual.variable, expected.variable);
        assert_eq!(
            actual.cases, expected.cases,
            "{} README order",
            expected.name
        );
        assert_eq!(actual.kind == TourKind::OwnWindow, expected.own_window);
        if expected.name == "markdown_tour" {
            assert_eq!(actual.title, "Markdown");
            assert_eq!(actual.doc_page, "development/markdown.md");
        }
        assert!(!actual.title.trim().is_empty());
        assert!(!actual.description.trim().is_empty());
        let _: yard_app::Init = actual.init;
    }
    assert_eq!(
        catalog()
            .iter()
            .filter(|e| e.kind == TourKind::OwnWindow)
            .count(),
        11
    );
}

#[test]
fn review_extensions_are_exactly_the_catalog_tours() {
    let expected: BTreeSet<_> = catalog().iter().map(|e| e.name).collect();
    let extensions = yard::dev::extensions();
    let actual: Vec<_> = extensions
        .iter()
        .filter(|(name, _)| name.ends_with("_tour"))
        .collect();
    assert_eq!(actual.len(), expected.len());
    assert_eq!(
        actual.iter().map(|(n, _)| *n).collect::<BTreeSet<_>>(),
        expected
    );
    for (name, init) in actual {
        assert!(
            std::ptr::fn_addr_eq(
                *init,
                catalog().iter().find(|e| e.name == *name).unwrap().init
            ),
            "review must use the catalog initializer for {name}"
        );
    }
    assert_eq!(
        extensions
            .iter()
            .filter(|(name, _)| *name == "tour_list")
            .count(),
        1
    );
}
