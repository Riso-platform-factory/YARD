//! Contract checks for the Lucide files `xtask import-lucide` writes into
//! `crates/yard_ui/assets/lucide/` (#64 part A, "Files" in
//! `docs/src/development/icon-set.md`): every file is converted to Zed's
//! `16x16` grid, none shares a name with Zed's files in `assets/icons/` or the
//! Zed keycaps bundled for key hints, none of the eleven left-out meanings (or a
//! known alias or deprecated name) is present, and there are exactly 2,134.
//!
//! Zed's own files are still checked byte for byte against Zed at the pin by
//! `icon_assets.rs`, which is kept unchanged.
//!
//! Assumed seams: the directory `crates/yard_ui/assets/lucide/` holds only
//! flat `<snake_case>.svg` files and `NOTICE`; each SVG is
//! `<svg xmlns=… width="16" height="16" viewBox="0 0 16 16" fill="none"
//! stroke="currentColor" stroke-width="2" stroke-linecap="round"
//! stroke-linejoin="round"><g transform="translate(.8 .8) scale(.6)">…</g></svg>`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

/// Lucide 1.89.0's 2,181 icons, less 19 deprecated, 11 meanings Zed has, and
/// the names Zed's files keep.
const EXPECTED_LUCIDE_ICONS: usize = 2_134;

/// The eleven Lucide icons whose meaning Zed's set already has.
const LEFT_OUT_MEANINGS: [&str; 11] = [
    "x",
    "minus",
    "triangle_exclamation_point",
    "circle_x",
    "chevron_left",
    "loader_circle",
    "user",
    "panel_left_open",
    "panel_left_close",
    "panel_right_open",
    "panel_right_close",
];

/// The Zed keycaps already bundled for key hints (not `IconName`s), whose
/// names are reserved.
const ZED_KEYCAPS: [&str; 14] = [
    "arrow_left",
    "arrow_right",
    "backspace",
    "command",
    "control",
    "delete",
    "escape",
    "option",
    "page_down",
    "page_up",
    "return",
    "shift",
    "space",
    "tab",
];

/// Old Lucide alias names and a deprecated icon named in the research; none
/// may appear as a file.
const KNOWN_ALIASES_AND_DEPRECATED: [&str; 11] = [
    "arrow_down_01",
    "alert_triangle",
    "triangle_alert",
    "x_circle",
    "help_circle",
    "more_horizontal",
    "sidebar_open",
    "sidebar_close",
    "trash_2",
    "loader_2",
    "swiss_franc",
];

/// The only elements Lucide 1.89.0 draws with.
const SHAPES: [&str; 6] = ["path", "circle", "rect", "line", "ellipse", "polyline"];

fn assets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets")
}

/// The stems of every `.svg` in `dir`, failing on anything that is not a flat
/// `.svg` file or one of `allowed_others`.
fn svg_stems(dir: &Path, allowed_others: &[&str]) -> BTreeSet<String> {
    let entries = fs::read_dir(dir).unwrap_or_else(|err| panic!("{}: {err}", dir.display()));
    let mut stems = BTreeSet::new();
    for entry in entries {
        let entry = entry.expect("read directory entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        if allowed_others.contains(&name.as_str()) {
            continue;
        }
        let path = entry.path();
        assert!(
            path.is_file(),
            "{}: only flat files are expected",
            path.display()
        );
        let stem = name
            .strip_suffix(".svg")
            .unwrap_or_else(|| panic!("{}: unexpected non-SVG file", path.display()));
        stems.insert(stem.to_owned());
    }
    stems
}

fn lucide_stems() -> BTreeSet<String> {
    svg_stems(&assets().join("lucide"), &["NOTICE"])
}

/// Why `text` is not a converted Lucide icon, if it is not one.
fn conversion_problem(text: &str) -> Option<String> {
    if text.contains('\r') {
        return Some("uses CR line endings".into());
    }
    if text.contains("<!--") {
        return Some("carries a comment".into());
    }
    let document = match roxmltree::Document::parse(text) {
        Ok(document) => document,
        Err(err) => return Some(format!("is not well-formed XML: {err}")),
    };
    let svg = document.root_element();
    if svg.tag_name().name() != "svg"
        || svg.tag_name().namespace() != Some("http://www.w3.org/2000/svg")
    {
        return Some("root is not an SVG <svg> element".into());
    }
    for (name, expected) in [
        ("width", "16"),
        ("height", "16"),
        ("viewBox", "0 0 16 16"),
        ("fill", "none"),
        ("stroke", "currentColor"),
        ("stroke-width", "2"),
        ("stroke-linecap", "round"),
        ("stroke-linejoin", "round"),
    ] {
        if svg.attribute(name) != Some(expected) {
            return Some(format!(
                "root has {name}={:?}, expected {expected:?}",
                svg.attribute(name)
            ));
        }
    }
    if svg.has_attribute("class") {
        return Some("root carries a class".into());
    }

    let children: Vec<_> = svg.children().filter(|node| node.is_element()).collect();
    let [group] = children.as_slice() else {
        return Some(format!(
            "root has {} child elements, expected one <g>",
            children.len()
        ));
    };
    if group.tag_name().name() != "g"
        || group.attribute("transform") != Some("translate(.8 .8) scale(.6)")
        || group.attributes().count() != 1
    {
        return Some(
            "root's child is not exactly <g transform=\"translate(.8 .8) scale(.6)\">".into(),
        );
    }
    if svg
        .children()
        .any(|node| node.is_text() && !node.text().unwrap_or_default().trim().is_empty())
    {
        return Some("root holds text outside the group".into());
    }

    let shapes: Vec<_> = group.children().filter(|node| node.is_element()).collect();
    if shapes.is_empty() {
        return Some("the group draws nothing".into());
    }
    for shape in shapes {
        let tag = shape.tag_name().name();
        if !SHAPES.contains(&tag) {
            return Some(format!("the group holds <{tag}>, not a Lucide shape"));
        }
        if shape.children().any(|node| node.is_element()) {
            return Some(format!("<{tag}> has child elements"));
        }
        for attribute in shape.attributes() {
            if matches!(attribute.name(), "href" | "transform" | "style" | "class") {
                return Some(format!("<{tag}> carries {}", attribute.name()));
            }
        }
    }
    None
}

#[test]
fn every_lucide_file_is_converted_to_zeds_grid() {
    let dir = assets().join("lucide");
    let stems = lucide_stems();
    assert!(!stems.is_empty(), "no Lucide SVGs in {}", dir.display());

    let mut problems = Vec::new();
    for stem in &stems {
        let path = dir.join(format!("{stem}.svg"));
        let bytes = fs::read(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        let Ok(text) = std::str::from_utf8(&bytes) else {
            problems.push(format!("{stem}.svg: is not UTF-8"));
            continue;
        };
        if let Some(problem) = conversion_problem(text) {
            problems.push(format!("{stem}.svg: {problem}"));
        }
    }
    assert!(
        problems.is_empty(),
        "{} of {} Lucide files are not converted:\n{}",
        problems.len(),
        stems.len(),
        problems.join("\n")
    );
}

#[test]
fn lucide_file_names_are_snake_case() {
    let bad: Vec<_> = lucide_stems()
        .into_iter()
        .filter(|stem| {
            !stem.starts_with(|c: char| c.is_ascii_lowercase())
                || !stem
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                || stem.contains("__")
                || stem.ends_with('_')
        })
        .collect();
    assert!(bad.is_empty(), "not snake_case: {bad:?}");
}

#[test]
fn no_lucide_file_shares_a_name_with_zeds_files_or_keycaps() {
    let lucide = lucide_stems();
    let zed = svg_stems(&assets().join("icons"), &["NOTICE", "LICENSES"]);
    for keycap in ZED_KEYCAPS {
        assert!(
            zed.contains(keycap),
            "keycap {keycap} is expected among Zed's bundled files"
        );
    }

    let shared: Vec<_> = lucide
        .iter()
        .filter(|stem| zed.contains(*stem) || ZED_KEYCAPS.contains(&stem.as_str()))
        .collect();
    assert!(
        shared.is_empty(),
        "Lucide files that share a name with Zed's (Zed's must win): {shared:?}"
    );
}

#[test]
fn left_out_meanings_aliases_and_deprecated_icons_are_absent() {
    let lucide = lucide_stems();
    let present: Vec<_> = LEFT_OUT_MEANINGS
        .iter()
        .chain(KNOWN_ALIASES_AND_DEPRECATED.iter())
        .filter(|stem| lucide.contains(**stem))
        .collect();
    assert!(present.is_empty(), "left-out icons present: {present:?}");
}

#[test]
fn lucide_set_has_2134_icons() {
    assert_eq!(lucide_stems().len(), EXPECTED_LUCIDE_ICONS);
}

#[test]
fn conversion_check_refuses_what_it_must() {
    let good = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\" viewBox=\"0 0 16 16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><g transform=\"translate(.8 .8) scale(.6)\"><path d=\"M3 10h18\" /></g></svg>\n";
    assert_eq!(conversion_problem(good), None);

    for (case, bad) in [
        ("24 grid", good.replace("0 0 16 16", "0 0 24 24")),
        (
            "no group",
            good.replace("<g transform=\"translate(.8 .8) scale(.6)\">", "")
                .replace("</g>", ""),
        ),
        ("wrong scale", good.replace("scale(.6)", "scale(.66)")),
        (
            "image",
            good.replace("<path d=\"M3 10h18\" />", "<image href=\"a.png\" />"),
        ),
        (
            "external href",
            good.replace(
                "<path d=\"M3 10h18\" />",
                "<path href=\"https://x\" d=\"M3 10h18\" />",
            ),
        ),
        ("comment", good.replace("<g ", "<!-- @license --><g ")),
        ("malformed", good.replace("</svg>", "")),
    ] {
        assert!(conversion_problem(&bad).is_some(), "{case} must be refused");
    }
}

#[test]
fn distinct_svgs_have_unique_hashes_and_single_trailing_lf() {
    let icons_dir = assets().join("icons");
    let lucide_dir = assets().join("lucide");

    let mut all_files: Vec<(String, Vec<u8>)> = Vec::new();
    for stem in svg_stems(&icons_dir, &["NOTICE", "LICENSES"]) {
        let path = icons_dir.join(format!("{stem}.svg"));
        let bytes = fs::read(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        all_files.push((format!("icons/{stem}.svg"), bytes));
    }
    for stem in lucide_stems() {
        let path = lucide_dir.join(format!("{stem}.svg"));
        let bytes = fs::read(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        all_files.push((format!("lucide/{stem}.svg"), bytes));
    }

    let mut bad_lf = Vec::new();
    let mut collisions = Vec::new();
    let mut unexpected_identical = Vec::new();
    let mut seen: BTreeMap<u64, (String, Vec<u8>)> = BTreeMap::new();

    for (label, bytes) in &all_files {
        if !bytes.ends_with(b"\n") || bytes.ends_with(b"\n\n") {
            bad_lf.push(label.clone());
        }

        let mut hasher = DefaultHasher::new();
        bytes.as_slice().hash(&mut hasher);
        let digest = hasher.finish();

        if let Some((prev_label, prev_bytes)) = seen.get(&digest) {
            if prev_bytes != bytes {
                collisions.push(format!(
                    "{prev_label} and {label} have distinct bytes with DefaultHasher digest {digest:#018x}"
                ));
            } else if !matches!(
                (prev_label.as_str(), label.as_str()),
                ("lucide/clock.svg", "lucide/clock_4.svg")
                    | ("lucide/clock_4.svg", "lucide/clock.svg")
            ) {
                unexpected_identical.push(format!("{prev_label} and {label}"));
            }
        } else {
            seen.insert(digest, (label.clone(), bytes.clone()));
        }
    }

    assert!(
        bad_lf.is_empty(),
        "every bundled SVG must end with exactly one LF: {bad_lf:?}"
    );
    assert!(
        collisions.is_empty(),
        "distinct SVGs must not share a DefaultHasher digest:\n{}",
        collisions.join("\n")
    );
    assert!(
        unexpected_identical.is_empty(),
        "only clock.svg and clock_4.svg are expected to have identical bytes: {unexpected_identical:?}"
    );

    let clock = fs::read(lucide_dir.join("clock.svg")).expect("lucide/clock.svg exists");
    let clock_4 = fs::read(lucide_dir.join("clock_4.svg")).expect("lucide/clock_4.svg exists");
    assert_eq!(
        clock, clock_4,
        "clock.svg and clock_4.svg should share identical canonical bytes"
    );
}

#[test]
fn ellipsis_is_bundled_under_zeds_icons_and_not_lucide() {
    let zed = svg_stems(&assets().join("icons"), &["NOTICE", "LICENSES"]);
    let lucide = lucide_stems();
    assert!(
        zed.contains("ellipsis"),
        "Zed's assets/icons/ellipsis.svg must exist"
    );
    assert!(
        !lucide.contains("ellipsis"),
        "Lucide's ellipsis must be left out when Zed's ellipsis.svg is bundled"
    );
}
