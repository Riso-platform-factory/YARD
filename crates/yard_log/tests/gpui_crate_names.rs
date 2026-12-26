use std::{collections::BTreeSet, fs, path::Path};

/// Platform crate names that `diagnostic_log.rs` must match after the GPUI pin move.
const EXPECTED_DIAGNOSTIC_CRATES: &[&str] = &["gpui_platform_linux", "gpui_platform_windows"];
/// Old crate names from the Zed `ddb90e5` pin that must no longer be matched.
const LEGACY_CRATE_NAMES: &[&str] = &["gpui_linux", "gpui_windows", "gpui_macos", "gpui_apple"];

fn workspace_lock_packages() -> BTreeSet<String> {
    let lock_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");
    let content = fs::read_to_string(&lock_path)
        .unwrap_or_else(|error| panic!("could not read {}: {error}", lock_path.display()));
    let mut packages = BTreeSet::new();
    let mut in_package = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed == "[[package]]" {
            in_package = true;
            continue;
        }
        if trimmed.starts_with('[') {
            in_package = false;
            continue;
        }
        if in_package
            && let Some(rest) = trimmed.strip_prefix("name = \"")
            && let Some(name) = rest.strip_suffix('"')
        {
            packages.insert(name.to_owned());
        }
    }
    packages
}

fn production_code(source: &str) -> &str {
    source.split("#[cfg(test)]").next().unwrap_or(source)
}

fn gpui_crate_prefix(literal: &str) -> Option<&str> {
    let name = literal.split_once("::").map_or(literal, |(name, _)| name);
    (name.starts_with("gpui_")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'))
    .then_some(name)
}

fn extract_diagnostic_log_crates(source: &str) -> BTreeSet<String> {
    let mut crates = BTreeSet::new();
    for line in production_code(source).lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        let mut rest = trimmed;
        while let Some(start) = rest.find('"') {
            let after_open = &rest[start + 1..];
            let Some(end) = after_open.find('"') else {
                break;
            };
            let literal = &after_open[..end];
            if let Some(name) = gpui_crate_prefix(literal) {
                crates.insert(name.to_owned());
            }
            rest = &after_open[end + 1..];
        }
    }
    crates
}

fn extract_known_error_crates(source: &str) -> BTreeSet<String> {
    let mut crates = BTreeSet::new();
    for line in production_code(source).lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("target: \"")
            && let Some(end) = rest.find('"')
            && let Some(name) = gpui_crate_prefix(&rest[..end])
        {
            crates.insert(name.to_owned());
        }
    }
    crates
}

#[test]
fn yard_log_gpui_platform_crate_names_exist_in_cargo_lock() {
    let packages = workspace_lock_packages();
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let diagnostic_source = fs::read_to_string(manifest_dir.join("src/diagnostic_log.rs"))
        .expect("read diagnostic_log.rs");
    let known_errors_source =
        fs::read_to_string(manifest_dir.join("src/lifecycle_trace/known_errors.rs"))
            .expect("read known_errors.rs");

    let diagnostic_crates = extract_diagnostic_log_crates(&diagnostic_source);
    let known_error_crates = extract_known_error_crates(&known_errors_source);
    let matched_crates: BTreeSet<_> = diagnostic_crates
        .union(&known_error_crates)
        .cloned()
        .collect();

    assert!(
        !diagnostic_crates.is_empty(),
        "expected to extract GPUI crate names from diagnostic_log.rs"
    );

    let mut problems = Vec::new();
    for name in EXPECTED_DIAGNOSTIC_CRATES {
        if !packages.contains(*name) {
            problems.push(format!(
                "Cargo.lock is missing expected GPUI platform crate {name}"
            ));
        }
        if !diagnostic_crates.contains(*name) {
            problems.push(format!(
                "diagnostic_log.rs does not match expected GPUI platform crate {name}"
            ));
        }
    }
    for name in &matched_crates {
        if !packages.contains(name) {
            problems.push(format!(
                "yard_log matches {name}, which is not a [[package]] in Cargo.lock"
            ));
        }
        if LEGACY_CRATE_NAMES.contains(&name.as_str()) {
            problems.push(format!("yard_log still matches legacy crate name {name}"));
        }
    }

    assert!(
        problems.is_empty(),
        "GPUI platform crate name mismatch:\n  {}",
        problems.join("\n  ")
    );
}
