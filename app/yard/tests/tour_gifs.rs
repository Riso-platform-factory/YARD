//! File-only acceptance tests for S46 (`tour-gifs`):
//! storyboards, recorded GIFs, manifest hashes and stats, feature-page embeds,
//! `docs/src/tours.md`, `docs/src/SUMMARY.md`, `app/yard/storyboard.toml`,
//! `docs/src/images/yard-tour.gif`, and `README.md`.
//!
//! Reads files only; never runs the application or the recorder.
#![cfg(feature = "dev")]

#[path = "tour_gifs_support/mod.rs"]
mod support;

use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use support::{html_escape_attr, html_escape_text, parse_gif, parse_storyboard, sha256_hex};
use yard::dev::tours::{Tour, TourKind, catalog};

const MAX_GIF_BYTES: usize = 800 * 1024;
const TOUR_WIDTH: u16 = 960;
const TOUR_HEIGHT: u16 = 600;
const MAX_PALETTE_COLORS: usize = 128;

const TOUR_GROUPS: &[(&str, &str)] = &[
    ("window-and-layout", "Window and layout"),
    ("controls", "Controls"),
    ("text-and-input", "Text and input"),
    ("data-and-files", "Data and files"),
    ("look-and-language", "Look and language"),
    ("accessibility", "Accessibility"),
    ("system", "System"),
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("repository root exists")
        .to_path_buf()
}

fn storyboard_path(tour: &Tour) -> PathBuf {
    repo_root()
        .join("examples")
        .join(tour.name)
        .join("storyboard.toml")
}

fn gif_path(tour: &Tour) -> PathBuf {
    repo_root()
        .join("docs/src/images/tours")
        .join(format!("{}.gif", tour.name))
}

fn relative_gif_srcs(doc_page: &str, tour_name: &str) -> Vec<String> {
    let depth = doc_page.matches('/').count();
    let plain = format!("{}images/tours/{tour_name}.gif", "../".repeat(depth));
    if depth == 0 {
        let dotted = format!("./{plain}");
        vec![plain, dotted]
    } else {
        vec![plain]
    }
}

fn assert_caption_line(line: &str, tour: &Tour, caption: &str, context: &str) {
    let escaped_caption = html_escape_text(caption);
    let escaped_title = html_escape_text(tour.title);
    match tour.kind {
        TourKind::Page => {
            let expected = format!(
                "<p><sub><code>cargo run -p yard dev</code>, tab <b>{escaped_title}</b>: {escaped_caption}</sub></p>"
            );
            assert_eq!(
                line, expected,
                "{context}: page tour caption must match contract HTML form"
            );
        }
        TourKind::OwnWindow => {
            assert!(
                line.starts_with("<p><sub>") && line.ends_with("</sub></p>"),
                "{context}: own-window caption must be wrapped in `<p><sub>...</sub></p>`, got `{line}`"
            );
            assert!(
                line.contains(tour.variable),
                "{context}: own-window caption must name variable `{}`, got `{line}`",
                tour.variable
            );
            assert!(
                line.contains("cargo run -p yard dev"),
                "{context}: own-window caption must include `cargo run -p yard dev`, got `{line}`"
            );
            assert!(
                line.contains(&escaped_caption),
                "{context}: own-window caption must include storyboard caption `{escaped_caption}`, got `{line}`"
            );
            assert!(
                !line.contains(", tab <b>"),
                "{context}: own-window caption must name its variable instead of the tab, got `{line}`"
            );
        }
    }
}

#[test]
fn every_catalog_tour_has_a_valid_storyboard() {
    let mut errors = Vec::new();
    for tour in catalog() {
        let path = storyboard_path(tour);
        let Ok(contents) = fs::read_to_string(&path) else {
            errors.push(format!("{}: missing {}", tour.name, path.display()));
            continue;
        };
        match parse_storyboard(&contents) {
            Err(err) => errors.push(format!("{}: invalid storyboard: {err}", tour.name)),
            Ok(board) => {
                if let Some(case) = board.case.as_deref() {
                    if !tour.cases.contains(&case) {
                        errors.push(format!(
                            "{}: storyboard case `{case}` is not in catalog cases {:?}",
                            tour.name, tour.cases
                        ));
                    }
                } else if tour.cases.is_empty() {
                    errors.push(format!("{}: catalog has no cases", tour.name));
                }
            }
        }
    }
    assert!(
        errors.is_empty(),
        "storyboard checks failed ({} problems):\n{}",
        errors.len(),
        errors.join("\n")
    );
}

#[test]
fn every_catalog_tour_has_a_valid_gif() {
    let mut errors = Vec::new();
    for tour in catalog() {
        let path = gif_path(tour);
        let Ok(bytes) = fs::read(&path) else {
            errors.push(format!("{}: missing {}", tour.name, path.display()));
            continue;
        };
        if bytes.is_empty() || bytes.len() > MAX_GIF_BYTES {
            errors.push(format!(
                "{}: GIF size {} bytes is outside 1..={MAX_GIF_BYTES}",
                tour.name,
                bytes.len()
            ));
        }
        match parse_gif(&bytes) {
            Err(err) => errors.push(format!("{}: invalid GIF: {err}", tour.name)),
            Ok(info) => {
                if (info.width, info.height) != (TOUR_WIDTH, TOUR_HEIGHT) {
                    errors.push(format!(
                        "{}: expected {TOUR_WIDTH}x{TOUR_HEIGHT}, got {}x{}",
                        tour.name, info.width, info.height
                    ));
                }
                if info.global_palette_colors == 0
                    || info.global_palette_colors > MAX_PALETTE_COLORS
                {
                    errors.push(format!(
                        "{}: global palette has {} colors (expected 1..={MAX_PALETTE_COLORS})",
                        tour.name, info.global_palette_colors
                    ));
                }
                if info.has_local_palette {
                    errors.push(format!("{}: GIF must not use local palettes", tour.name));
                }
                if !info.loops_forever {
                    errors.push(format!("{}: GIF must loop forever", tour.name));
                }
                if info.frames == 0 {
                    errors.push(format!("{}: GIF has zero frames", tour.name));
                }
                if !(4_000..=20_000).contains(&info.total_ms) {
                    errors.push(format!(
                        "{}: GIF duration {} ms is outside 4000..=20000 ms",
                        tour.name, info.total_ms
                    ));
                }
            }
        }
    }
    assert!(
        errors.is_empty(),
        "tour GIF checks failed ({} problems):\n{}",
        errors.len(),
        errors.join("\n")
    );
}

#[test]
fn manifest_matches_catalog_storyboards_and_gifs() {
    let manifest_path = repo_root().join("docs/src/images/tours/manifest.json");
    let text = fs::read_to_string(&manifest_path)
        .unwrap_or_else(|err| panic!("missing {}: {err}", manifest_path.display()));
    let parsed: Value = serde_json::from_str(&text)
        .unwrap_or_else(|err| panic!("{} is not valid JSON: {err}", manifest_path.display()));
    let entries = parsed
        .as_array()
        .expect("manifest.json must be a JSON array in catalog order");

    let tours = catalog();
    assert_eq!(
        entries.len(),
        tours.len(),
        "manifest.json must have one entry per tour in catalog()"
    );

    let mut errors = Vec::new();
    for (idx, (entry, tour)) in entries.iter().zip(tours.iter()).enumerate() {
        let actual_name = entry.get("tour").and_then(Value::as_str);
        if actual_name != Some(tour.name) {
            errors.push(format!(
                "manifest[{idx}]: expected tour `{}`, got {actual_name:?}",
                tour.name
            ));
            continue;
        }

        let sb_path = storyboard_path(tour);
        match fs::read(&sb_path) {
            Err(err) => errors.push(format!("{}: cannot read storyboard: {err}", tour.name)),
            Ok(sb_bytes) => {
                let expected_sha = sha256_hex(&sb_bytes);
                let actual_sha = entry.get("storyboard_sha256").and_then(Value::as_str);
                if actual_sha != Some(expected_sha.as_str()) {
                    errors.push(format!(
                        "{}: storyboard_sha256 mismatch (expected {expected_sha}, got {actual_sha:?})",
                        tour.name
                    ));
                }
            }
        }

        let g_path = gif_path(tour);
        match fs::read(&g_path) {
            Err(err) => errors.push(format!("{}: cannot read GIF: {err}", tour.name)),
            Ok(gif_bytes) => {
                let actual_bytes = entry.get("bytes").and_then(Value::as_u64);
                if actual_bytes != Some(gif_bytes.len() as u64) {
                    errors.push(format!(
                        "{}: bytes mismatch (expected {}, got {actual_bytes:?})",
                        tour.name,
                        gif_bytes.len()
                    ));
                }
                match parse_gif(&gif_bytes) {
                    Err(err) => errors.push(format!("{}: invalid GIF: {err}", tour.name)),
                    Ok(info) => {
                        let actual_frames = entry.get("frames").and_then(Value::as_u64);
                        if actual_frames != Some(info.frames as u64) {
                            errors.push(format!(
                                "{}: frames mismatch (expected {}, got {actual_frames:?})",
                                tour.name, info.frames
                            ));
                        }
                        let actual_ms = entry.get("ms").and_then(Value::as_u64);
                        if actual_ms != Some(info.total_ms) {
                            errors.push(format!(
                                "{}: ms mismatch (expected {}, got {actual_ms:?})",
                                tour.name, info.total_ms
                            ));
                        }
                    }
                }
            }
        }
    }

    assert!(
        errors.is_empty(),
        "manifest.json checks failed ({} problems):\n{}",
        errors.len(),
        errors.join("\n")
    );
}

#[test]
fn every_feature_page_embeds_its_tour_gif_under_the_title() {
    let docs_root = repo_root().join("docs/src");
    let mut seen_pages = BTreeSet::new();

    for tour in catalog() {
        let doc_page = tour.doc_page;
        assert!(
            !doc_page.is_empty(),
            "{}: catalog `doc_page` must be non-empty",
            tour.name
        );
        assert!(
            seen_pages.insert(doc_page),
            "{}: duplicate `doc_page` `{doc_page}` in catalog",
            tour.name
        );

        let page_path = docs_root.join(doc_page);
        let page_text = fs::read_to_string(&page_path).unwrap_or_else(|err| {
            panic!(
                "{}: feature page {} missing: {err}",
                tour.name,
                page_path.display()
            )
        });

        let sb_text = fs::read_to_string(storyboard_path(tour)).unwrap_or_else(|err| {
            panic!("{}: storyboard missing: {err}", tour.name);
        });
        let board = parse_storyboard(&sb_text)
            .unwrap_or_else(|err| panic!("{}: invalid storyboard: {err}", tour.name));

        let non_empty: Vec<&str> = page_text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        assert!(
            non_empty.len() >= 3 && non_empty[0].starts_with("# "),
            "{}: {} must start with a `# ` title followed by GIF and caption",
            tour.name,
            doc_page
        );

        let escaped_alt = html_escape_attr(&board.alt);
        let valid_img_lines: Vec<String> = relative_gif_srcs(doc_page, tour.name)
            .into_iter()
            .map(|src| format!(r#"<p><img src="{src}" alt="{escaped_alt}" width="960" /></p>"#))
            .collect();
        assert!(
            valid_img_lines
                .iter()
                .any(|expected| non_empty[1] == expected),
            "{}: {} must embed its GIF right under the page title as one of {:?}, got `{}`",
            tour.name,
            doc_page,
            valid_img_lines,
            non_empty[1]
        );

        assert_caption_line(
            non_empty[2],
            tour,
            &board.caption,
            &format!("{} ({doc_page})", tour.name),
        );
    }
}

#[test]
fn tours_page_lists_every_tour_in_groups_with_gif_alt_caption_and_link() {
    let tours_md_path = repo_root().join("docs/src/tours.md");
    let text = fs::read_to_string(&tours_md_path)
        .unwrap_or_else(|err| panic!("missing {}: {err}", tours_md_path.display()));

    // Locate all 7 tour-list group headings in exact order.
    let mut group_positions: Vec<(&str, &str, usize)> = Vec::new();
    for &(group_id, heading) in TOUR_GROUPS {
        let marker = format!("## {heading}");
        let pos = text
            .lines()
            .enumerate()
            .find_map(|(idx, line)| (line.trim() == marker).then_some(idx))
            .unwrap_or_else(|| panic!("docs/src/tours.md missing group heading `{marker}`"));
        if let Some(&(_, prev_heading, prev_pos)) = group_positions.last() {
            assert!(
                pos > prev_pos,
                "docs/src/tours.md group `{heading}` must appear after `{prev_heading}`"
            );
        }
        group_positions.push((group_id, heading, pos));
    }

    let lines: Vec<&str> = text.lines().collect();
    let mut group_slices: BTreeMap<&str, &[&str]> = BTreeMap::new();
    for (idx, &(group_id, _, start_line)) in group_positions.iter().enumerate() {
        let end_line = group_positions
            .get(idx + 1)
            .map(|&(_, _, next)| next)
            .unwrap_or(lines.len());
        group_slices.insert(group_id, &lines[start_line..end_line]);
    }

    for tour in catalog() {
        let group_lines = group_slices
            .get(tour.group)
            .unwrap_or_else(|| panic!("{}: unknown group `{}`", tour.name, tour.group));

        let sb_text = fs::read_to_string(storyboard_path(tour))
            .unwrap_or_else(|err| panic!("{}: missing storyboard: {err}", tour.name));
        let board = parse_storyboard(&sb_text)
            .unwrap_or_else(|err| panic!("{}: invalid storyboard: {err}", tour.name));

        // Find the tour's `### ` heading under its group.
        let heading_idx = group_lines
            .iter()
            .position(|line| {
                let trimmed = line.trim();
                trimmed.starts_with("### ") && trimmed.contains(tour.title)
            })
            .unwrap_or_else(|| {
                panic!(
                    "{}: missing `### ` heading for `{}` under group `{}` in docs/src/tours.md",
                    tour.name, tour.title, tour.group
                )
            });

        let section_end = group_lines[heading_idx + 1..]
            .iter()
            .position(|line| {
                let trimmed = line.trim();
                trimmed.starts_with("### ") || trimmed.starts_with("## ")
            })
            .map(|offset| heading_idx + 1 + offset)
            .unwrap_or(group_lines.len());
        let section: Vec<&str> = group_lines[heading_idx..section_end]
            .iter()
            .map(|line| line.trim())
            .collect();

        let escaped_alt = html_escape_attr(&board.alt);
        let valid_img_lines = [
            format!(
                r#"<p><img src="images/tours/{}.gif" alt="{escaped_alt}" width="960" /></p>"#,
                tour.name
            ),
            format!(
                r#"<p><img src="./images/tours/{}.gif" alt="{escaped_alt}" width="960" /></p>"#,
                tour.name
            ),
        ];
        assert!(
            section
                .iter()
                .any(|line| valid_img_lines.iter().any(|expected| line == expected)),
            "{}: docs/src/tours.md section must embed its GIF in contract HTML form ({valid_img_lines:?})",
            tour.name
        );

        let escaped_caption = html_escape_text(&board.caption);
        assert!(
            section.iter().any(|line| line.contains(&escaped_caption)),
            "{}: docs/src/tours.md section must contain its caption `{escaped_caption}`",
            tour.name
        );

        let doc_page = tour.doc_page;
        let link_targets = [
            format!("({doc_page})"),
            format!("(./{doc_page})"),
            format!(r#"href="{doc_page}""#),
            format!(r#"href="./{doc_page}""#),
        ];
        assert!(
            section
                .iter()
                .any(|line| link_targets.iter().any(|target| line.contains(target))),
            "{}: docs/src/tours.md section must link to its feature page `{doc_page}`",
            tour.name
        );
    }
}

#[test]
fn summary_lists_tours_after_getting_started() {
    let summary_path = repo_root().join("docs/src/SUMMARY.md");
    let text = fs::read_to_string(&summary_path)
        .unwrap_or_else(|err| panic!("missing {}: {err}", summary_path.display()));
    let entries: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("- ["))
        .collect();

    let getting_started_idx = entries
        .iter()
        .position(|line| {
            line.contains("(./getting-started.md)") || line.contains("(getting-started.md)")
        })
        .expect("SUMMARY.md must list Getting Started");

    let next_entry = entries
        .get(getting_started_idx + 1)
        .expect("SUMMARY.md must have an entry right after Getting Started");
    assert!(
        next_entry.contains("(./tours.md)") || next_entry.contains("(tours.md)"),
        "expected `tours.md` immediately after Getting Started in SUMMARY.md, got `{next_entry}`"
    );
}

#[test]
fn readme_gif_storyboard_and_tours_link() {
    let root = repo_root();

    // 1. `app/yard/storyboard.toml` exists and parses.
    let yard_sb_path = root.join("app/yard/storyboard.toml");
    let yard_sb_text = fs::read_to_string(&yard_sb_path)
        .unwrap_or_else(|err| panic!("missing {}: {err}", yard_sb_path.display()));
    let _board = parse_storyboard(&yard_sb_text)
        .unwrap_or_else(|err| panic!("invalid {}: {err}", yard_sb_path.display()));

    // 2. `docs/src/images/yard-tour.gif` is 960 wide and at most 800 KB.
    let yard_gif_path = root.join("docs/src/images/yard-tour.gif");
    let gif_bytes = fs::read(&yard_gif_path)
        .unwrap_or_else(|err| panic!("missing {}: {err}", yard_gif_path.display()));
    assert!(
        !gif_bytes.is_empty() && gif_bytes.len() <= MAX_GIF_BYTES,
        "yard-tour.gif size {} bytes exceeds {MAX_GIF_BYTES} bytes",
        gif_bytes.len()
    );
    let info = parse_gif(&gif_bytes)
        .unwrap_or_else(|err| panic!("invalid {}: {err}", yard_gif_path.display()));
    assert_eq!(info.width, TOUR_WIDTH, "yard-tour.gif must be 960 wide");
    assert!(info.height > 0, "yard-tour.gif must have positive height");
    assert!(info.loops_forever, "yard-tour.gif must loop forever");

    // 3. README links `docs/src/tours.md` right under its GIF with "Every tour, recorded".
    let readme_path = root.join("README.md");
    let readme = fs::read_to_string(&readme_path)
        .unwrap_or_else(|err| panic!("missing {}: {err}", readme_path.display()));
    let gif_pos = readme
        .find("docs/src/images/yard-tour.gif")
        .expect("README.md must embed docs/src/images/yard-tour.gif");
    let after_gif = &readme[gif_pos..];
    let header_end = after_gif.find("\n---").unwrap_or(after_gif.len());
    let under_gif = &after_gif[..header_end];

    let has_html_link =
        under_gif.contains(r#"<a href="docs/src/tours.md">Every tour, recorded</a>"#);
    let has_md_link = under_gif.contains("[Every tour, recorded](docs/src/tours.md)");
    assert!(
        has_html_link || has_md_link,
        "README.md must link `docs/src/tours.md` with \"Every tour, recorded\" right under its GIF:\n{under_gif}"
    );
}
