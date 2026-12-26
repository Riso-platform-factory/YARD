//! Source check for YARD#199 slice 4: no temporary GPUI deprecation
//! allowances, legacy menu aliases, or redundant test-platform overrides
//! remain in the repository.
//!
//! Scans every `.rs` file under `crates/`, `app/`, `extensions/`, `examples/`,
//! and `tooling/` (including `tooling/xtask/templates/`), skipping `target/`,
//! `.git/`, `.temp/`, and this test file itself.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const SOURCE_ROOTS: &[&str] = &["crates", "app", "extensions", "examples", "tooling"];
const SKIP_DIRS: &[&str] = &["target", ".git", ".temp"];

/// This file names the forbidden markers, legacy types, and method overrides
/// in its own constants and comments, so it must skip itself when scanning.
const SELF_PATH: &str = "app/yard/tests/no_deprecation_allowances.rs";

const TODO_MARKER: &str = "TODO(gpui-deprecations)";
const LEGACY_MENU_NAMES: &[&str] = &["OwnedMenu", "OwnedMenuItem"];

/// Files allowed to mention legacy menu names inside string literals only
/// (for example, when asserting generated files do not contain them).
const ALLOWED_LEGACY_MENU_IN_STRINGS: &[(&str, &str)] = &[(
    "tooling/xtask/tests/new_app.rs",
    "asserts generated tests/startup.rs does not contain OwnedMenu or OwnedMenuItem",
)];

/// The six test platform doubles whose duplicate overrides can use GPUI's
/// default `background_executor`, `install_menus` (replacing `set_menus`),
/// and `keyboard_mapper`.
const PLATFORM_DOUBLES: &[&str] = &[
    "crates/yard_shell/tests/button_a11y_click.rs",
    "crates/yard_shell/tests/controls_a_a11y_actions.rs",
    "crates/yard_shell/tests/text_area_grow_a11y.rs",
    "crates/yard_shell/tests/support/export_quit_platform.rs",
    "crates/yard_shell/tests/support/extension_data_platform.rs",
    "crates/yard_shell/tests/support/printing_platform.rs",
];

const FORBIDDEN_PLATFORM_METHODS: &[&str] =
    &["background_executor", "set_menus", "keyboard_mapper"];

struct AllowedDeprecated {
    path: &'static str,
    /// Symbol expected shortly after the attribute so unrelated allowances
    /// added elsewhere in the same file still fail.
    guarded_symbol: &'static str,
    max_count: usize,
    reason: &'static str,
}

const ALLOWED_ALLOW_DEPRECATED: &[AllowedDeprecated] = &[AllowedDeprecated {
    path: "crates/yard_shell/src/printing/print/macos.rs",
    guarded_symbol: "beginSheetWithPrintInfo_modalForWindow_delegate_didEndSelector_contextInfo",
    max_count: 1,
    reason: "AppKit NSPrintPanel.rs:215-218 deprecates the pre-macOS-14 delegate selector with no GPUI replacement; macOS 14+ uses beginSheetUsingPrintInfo_onWindow_completionHandler.",
}];

const GUARDED_LOOKAHEAD_LINES: usize = 6;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Kind {
    TodoMarker,
    AllowDeprecated,
    LegacyMenuName,
    PlatformOverride,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::TodoMarker => "TODO(gpui-deprecations)",
            Self::AllowDeprecated => "allow(deprecated)",
            Self::LegacyMenuName => "legacy menu name",
            Self::PlatformOverride => "platform double override",
        }
    }
}

struct Violation {
    file: String,
    line: usize,
    kind: Kind,
    detail: &'static str,
    text: String,
}

type AllowedMap = BTreeMap<&'static str, &'static AllowedDeprecated>;
type ViolationCounts = BTreeMap<Kind, usize>;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root exists")
        .to_path_buf()
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn contains_ident(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut pos = 0;
    while let Some(rel) = haystack[pos..].find(needle) {
        let start = pos + rel;
        let end = start + needle.len();
        let left_ok = start == 0 || !is_ident_byte(bytes[start - 1]);
        let right_ok = end == bytes.len() || !is_ident_byte(bytes[end]);
        if left_ok && right_ok {
            return true;
        }
        pos = end;
    }
    false
}

/// Returns a copy of `source` with line comments, block comments, and the
/// contents of string/char literals stripped while preserving line count so
/// reported line numbers match the original file.
fn strip_comments_and_strings(source: &str) -> String {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;

    while i < len {
        // Line comment.
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Nested block comment.
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let mut depth = 1usize;
            i += 2;
            while i < len && depth > 0 {
                if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    if bytes[i] == b'\n' {
                        out.push('\n');
                    }
                    i += 1;
                }
            }
            continue;
        }
        // Raw string literal: r"...", r#"..."#, br#"..."#, cr#"..."#.
        let prev_is_ident = i > 0 && is_ident_byte(bytes[i - 1]);
        if !prev_is_ident {
            let mut j = i;
            if (bytes[i] == b'b' || bytes[i] == b'c') && i + 1 < len && bytes[i + 1] == b'r' {
                j += 2;
            } else if bytes[i] == b'r' {
                j += 1;
            }
            if j > i {
                let mut k = j;
                while k < len && bytes[k] == b'#' {
                    k += 1;
                }
                if k < len && bytes[k] == b'"' {
                    let hashes = k - j;
                    let mut end = None;
                    let mut p = k + 1;
                    while p < len {
                        if bytes[p] == b'"'
                            && p + hashes < len
                            && bytes[p + 1..=p + hashes].iter().all(|&b| b == b'#')
                        {
                            end = Some(p + 1 + hashes);
                            break;
                        }
                        p += 1;
                    }
                    if let Some(end) = end {
                        out.push_str("\"\"");
                        for _ in source[i..end].bytes().filter(|&b| b == b'\n') {
                            out.push('\n');
                        }
                        i = end;
                        continue;
                    }
                }
            }
        }
        // Character literal (avoid lifetimes such as 'a or 'static).
        if bytes[i] == b'\'' {
            if i + 2 < len && bytes[i + 1] == b'\\' {
                if let Some(rel_end) = source[i + 2..].find('\'')
                    && rel_end <= 10
                {
                    out.push_str("''");
                    i = i + 2 + rel_end + 1;
                    continue;
                }
            } else if i + 2 < len && bytes[i + 2] == b'\'' {
                out.push_str("''");
                i += 3;
                continue;
            } else if let Some(ch) = source[i + 1..].chars().next() {
                let end = i + 1 + ch.len_utf8();
                if end < len && bytes[end] == b'\'' {
                    out.push_str("''");
                    i = end + 1;
                    continue;
                }
            }
        }
        // Byte/C/regular string literal.
        if bytes[i] == b'"' {
            let mut j = i + 1;
            while j < len {
                if bytes[j] == b'\\' {
                    j = (j + 2).min(len);
                    continue;
                }
                if bytes[j] == b'"' {
                    j += 1;
                    break;
                }
                j += 1;
            }
            out.push_str("\"\"");
            for _ in source[i..j].bytes().filter(|&b| b == b'\n') {
                out.push('\n');
            }
            i = j;
            continue;
        }
        let ch = source[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Returns true if `line` (with comments already stripped) contains an
/// `allow(...)` lint list mentioning `deprecated`, ignoring ASCII whitespace.
fn line_allows_deprecated(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes = compact.as_bytes();
    let mut pos = 0;

    while let Some(rel) = compact[pos..].find("allow(") {
        let start = pos + rel;
        let left_ok = start == 0 || !is_ident_byte(bytes[start - 1]);
        let inner_start = start + "allow(".len();
        pos = inner_start;
        if !left_ok {
            continue;
        }
        let Some(close_rel) = compact[inner_start..].find(')') else {
            continue;
        };
        let inner = &compact[inner_start..inner_start + close_rel];
        if inner.split(',').any(|item| item == "deprecated") {
            return true;
        }
    }
    false
}

/// Returns the first forbidden platform method defined on `line`, if any.
fn forbidden_platform_method(line: &str) -> Option<&'static str> {
    let bytes = line.as_bytes();
    let mut pos = 0;

    while let Some(rel) = line[pos..].find("fn") {
        let fn_start = pos + rel;
        let fn_end = fn_start + 2;
        pos = fn_end;
        let left_ok = fn_start == 0 || !is_ident_byte(bytes[fn_start - 1]);
        let right_ok = fn_end < bytes.len() && bytes[fn_end].is_ascii_whitespace();
        if !left_ok || !right_ok {
            continue;
        }
        let mut name_start = fn_end;
        while name_start < bytes.len() && bytes[name_start].is_ascii_whitespace() {
            name_start += 1;
        }
        let mut name_end = name_start;
        while name_end < bytes.len() && is_ident_byte(bytes[name_end]) {
            name_end += 1;
        }
        let name = &line[name_start..name_end];
        if let Some(&method) = FORBIDDEN_PLATFORM_METHODS.iter().find(|&&m| m == name) {
            return Some(method);
        }
    }
    None
}

fn collect_rs_files(dir: &Path, repo: &Path, out: &mut BTreeSet<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let skip = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| SKIP_DIRS.contains(&name));
            if !skip {
                collect_rs_files(&path, repo, out);
            }
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            let rel = path
                .strip_prefix(repo)
                .expect("scanned path is inside repository")
                .to_string_lossy()
                .replace('\\', "/");
            if rel != SELF_PATH {
                out.insert(rel);
            }
        }
    }
}

fn is_allowed_deprecated(
    rel: &str,
    line_index: usize,
    code_lines: &[&str],
    allowed: &AllowedMap,
    used_counts: &mut BTreeMap<&'static str, usize>,
) -> bool {
    let Some(&entry) = allowed.get(rel) else {
        return false;
    };
    let end = (line_index + 1 + GUARDED_LOOKAHEAD_LINES).min(code_lines.len());
    let guards_expected_symbol = code_lines[line_index..end]
        .iter()
        .any(|candidate| contains_ident(candidate, entry.guarded_symbol));
    if !guards_expected_symbol {
        return false;
    }
    let count = used_counts.entry(entry.path).or_insert(0);
    if *count >= entry.max_count {
        return false;
    }
    *count += 1;
    true
}

#[test]
fn no_temporary_gpui_deprecation_allowances_remain() {
    let repo = repository();
    let mut allowed: AllowedMap = BTreeMap::new();
    for entry in ALLOWED_ALLOW_DEPRECATED {
        assert!(
            !entry.reason.is_empty(),
            "allowed exception for {} must state a reason",
            entry.path
        );
        assert!(
            repo.join(entry.path).is_file(),
            "allowed exception file {} does not exist",
            entry.path
        );
        assert!(
            allowed.insert(entry.path, entry).is_none(),
            "duplicate allowed exception for {}",
            entry.path
        );
    }

    let doubles: BTreeSet<&str> = PLATFORM_DOUBLES.iter().copied().collect();
    for path in PLATFORM_DOUBLES {
        assert!(
            repo.join(path).is_file(),
            "expected test platform double {path} does not exist"
        );
    }

    let legacy_strings_allowed: BTreeSet<&str> = ALLOWED_LEGACY_MENU_IN_STRINGS
        .iter()
        .map(|(path, reason)| {
            assert!(
                !reason.is_empty(),
                "legacy-menu string exception for {path} must state a reason"
            );
            assert!(
                repo.join(path).is_file(),
                "legacy-menu string exception file {path} does not exist"
            );
            *path
        })
        .collect();

    let mut files = BTreeSet::new();
    for root in SOURCE_ROOTS {
        collect_rs_files(&repo.join(root), &repo, &mut files);
    }

    let mut violations = Vec::new();
    let mut used_allowed_counts: BTreeMap<&'static str, usize> = BTreeMap::new();

    for rel in files {
        let raw = fs::read_to_string(repo.join(&rel))
            .unwrap_or_else(|error| panic!("failed to read {rel}: {error}"));
        let stripped = strip_comments_and_strings(&raw);
        let raw_lines: Vec<&str> = raw.lines().collect();
        let code_lines: Vec<&str> = stripped.lines().collect();
        let is_double = doubles.contains(rel.as_str());
        let allow_legacy_in_strings = legacy_strings_allowed.contains(rel.as_str());

        for (idx, raw_line) in raw_lines.iter().enumerate() {
            let line_no = idx + 1;
            let code_line = code_lines.get(idx).copied().unwrap_or("");

            if raw_line.contains(TODO_MARKER) {
                violations.push(Violation {
                    file: rel.clone(),
                    line: line_no,
                    kind: Kind::TodoMarker,
                    detail: TODO_MARKER,
                    text: raw_line.trim().to_owned(),
                });
            }

            if line_allows_deprecated(code_line)
                && !is_allowed_deprecated(
                    &rel,
                    idx,
                    &code_lines,
                    &allowed,
                    &mut used_allowed_counts,
                )
            {
                violations.push(Violation {
                    file: rel.clone(),
                    line: line_no,
                    kind: Kind::AllowDeprecated,
                    detail: "allow(deprecated)",
                    text: raw_line.trim().to_owned(),
                });
            }

            let menu_haystack = if allow_legacy_in_strings {
                code_line
            } else {
                raw_line
            };
            for &legacy in LEGACY_MENU_NAMES {
                if contains_ident(menu_haystack, legacy) {
                    violations.push(Violation {
                        file: rel.clone(),
                        line: line_no,
                        kind: Kind::LegacyMenuName,
                        detail: legacy,
                        text: raw_line.trim().to_owned(),
                    });
                }
            }

            if is_double && let Some(method) = forbidden_platform_method(code_line) {
                violations.push(Violation {
                    file: rel.clone(),
                    line: line_no,
                    kind: Kind::PlatformOverride,
                    detail: method,
                    text: raw_line.trim().to_owned(),
                });
            }
        }
    }

    if !violations.is_empty() {
        let mut counts: ViolationCounts = BTreeMap::new();
        for violation in &violations {
            *counts.entry(violation.kind).or_insert(0) += 1;
        }
        let summary = [
            Kind::TodoMarker,
            Kind::AllowDeprecated,
            Kind::LegacyMenuName,
            Kind::PlatformOverride,
        ]
        .iter()
        .map(|&kind| {
            format!(
                "{}: {}",
                kind.label(),
                counts.get(&kind).copied().unwrap_or(0)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
        let details = violations
            .iter()
            .map(|v| format!("{}:{}: [{}] {}", v.file, v.line, v.detail, v.text))
            .collect::<Vec<_>>()
            .join("\n");
        panic!(
            "{} temporary GPUI deprecation violation(s) remain ({summary}):\n{details}",
            violations.len()
        );
    }
}
