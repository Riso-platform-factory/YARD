#![cfg(feature = "dev")]
//! Pins `cargo xtask gallery-baseline [--out <dir>] --dry-run`: it plans One
//! Light and One Dark captures for all 24 gallery pages plus the 3 open-surface
//! baseline states (`menu-open`, `popover-open`, `dropdown-open`) under
//! `<dir>/<appearance>/<case>.png` (default `examples/ui_gallery/baseline/`)
//! without requiring a GPU or writing files on `--dry-run`.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Command,
};

const ALL_PAGES: &[&str] = &[
    "text",
    "icon",
    "button",
    "divider",
    "modal",
    "list",
    "text-input",
    "scroll",
    "key-hint",
    "tooltip",
    "window-controls",
    "checkbox",
    "radio-group",
    "toggle-button-group",
    "switch",
    "slider",
    "number-field",
    "text-field",
    "text-area",
    "dropdown",
    "menu",
    "popover",
    "toast",
    "card",
];

const OPEN_SURFACE_STATES: &[&str] = &["menu-open", "popover-open", "dropdown-open"];

const APPEARANCES: &[&str] = &["light", "dark"];

fn expected_plan(out_dir: &Path) -> BTreeSet<PathBuf> {
    let mut expected = BTreeSet::new();
    for appearance in APPEARANCES {
        for case in ALL_PAGES.iter().chain(OPEN_SURFACE_STATES) {
            expected.insert(out_dir.join(appearance).join(format!("{case}.png")));
        }
    }
    expected
}

fn parse_planned_paths(stdout: &str, repo_root: &Path) -> Vec<PathBuf> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let path = PathBuf::from(line);
            if path.is_absolute() {
                path
            } else {
                repo_root.join(path)
            }
        })
        .collect()
}

#[test]
fn help_documents_gallery_baseline_flags() {
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["gallery-baseline", "--help"])
        .output()
        .expect("xtask binary runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "expected `xtask gallery-baseline --help` to succeed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("--out") && stdout.contains("--dry-run"),
        "expected `--help` to document `--out` and `--dry-run`:\n{stdout}"
    );
}

#[test]
fn dry_run_plans_all_pages_in_light_and_dark_under_default_baseline_dir() {
    let repo_root = xtask::repository();
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(&repo_root)
        .args(["gallery-baseline", "--dry-run"])
        .output()
        .expect("xtask binary runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "expected `xtask gallery-baseline --dry-run` to succeed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );

    let planned = parse_planned_paths(&stdout, &repo_root);
    let expected = expected_plan(&repo_root.join("examples/ui_gallery/baseline"));
    assert_eq!(
        planned.len(),
        expected.len(),
        "expected {} planned PNGs (2 appearances x {} cases), got {}:\n{stdout}",
        expected.len(),
        ALL_PAGES.len() + OPEN_SURFACE_STATES.len(),
        planned.len()
    );
    let planned_set: BTreeSet<PathBuf> = planned.into_iter().collect();
    assert_eq!(
        planned_set, expected,
        "planned baseline paths do not match expected <dir>/<appearance>/<page>.png set"
    );
}

#[test]
fn dry_run_respects_custom_out_dir_and_writes_nothing() {
    let repo_root = xtask::repository();
    let temp = tempfile::tempdir().unwrap();
    let custom_out = temp.path().join("custom-baseline");
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(&repo_root)
        .args([
            "gallery-baseline",
            "--out",
            custom_out.to_str().unwrap(),
            "--dry-run",
        ])
        .output()
        .expect("xtask binary runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "expected `xtask gallery-baseline --out <dir> --dry-run` to succeed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        !custom_out.exists(),
        "`--dry-run` must not create the output directory or write any files"
    );

    let planned = parse_planned_paths(&stdout, &repo_root);
    let expected = expected_plan(&custom_out);
    assert_eq!(
        planned.len(),
        expected.len(),
        "expected {} planned PNGs under {}, got {}:\n{stdout}",
        expected.len(),
        custom_out.display(),
        planned.len()
    );
    let planned_set: BTreeSet<PathBuf> = planned.into_iter().collect();
    assert_eq!(
        planned_set, expected,
        "planned baseline paths under custom `--out` do not match expected set"
    );
}
