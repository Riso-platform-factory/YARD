//! Source check for YARD#199: every file with `#[gpui::test]` that installs a `log`
//! logger or calls `yard_test` / `yard_log_capture` capture helpers must install its logger before `main`.
//!
//! - Own-logger files call `log::set_logger` / `log::set_boxed_logger` only inside a
//!   `#[ctor::ctor(...)]` function.
//! - Capture files contain `yard_test::install_before_main!();` or
//!   `yard_log_capture::install_before_main!();`.

#[path = "support/test_sources.rs"]
mod test_sources;
use test_sources::{collect_files, repository, strip_source};

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

/// Special files exempted from this check, each with its reason.
const ALLOW: &[(&str, &str)] = &[
    (
        "crates/yard_log_capture/tests/logs_capture_logs_subscriber_conflict.rs",
        "intentionally installs a conflicting global tracing subscriber and log logger inside the test body",
    ),
    (
        "crates/yard_log_capture/tests/logs_logger_conflict.rs",
        "intentionally installs a conflicting log logger inside the test body",
    ),
];

const CAPTURE_FNS: &[&str] = &[
    "capture_logs",
    "capture_trace",
    "capture_logs_on_all_threads",
];

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_word_boundary(bytes: &[u8], idx: usize) -> bool {
    idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric() && bytes[idx - 1] != b'_'
}

fn is_word_end(bytes: &[u8], idx: usize) -> bool {
    idx >= bytes.len() || !bytes[idx].is_ascii_alphanumeric() && bytes[idx] != b'_'
}

fn has_gpui_test(ns: &str) -> bool {
    let bytes = ns.as_bytes();
    let mut pos = 0;
    while let Some(rel) = ns[pos..].find('#') {
        let mut i = pos + rel + 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'[' {
            let start = i + 1;
            if let Some(end_rel) = ns[start..].find(']') {
                let compact: String = ns[start..start + end_rel]
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                if compact == "gpui::test" || compact.starts_with("gpui::test(") {
                    return true;
                }
            }
        }
        pos = i;
    }
    false
}

fn has_install_before_main(ns: &str) -> bool {
    let compact: String = ns.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains("yard_test::install_before_main!();")
        || compact.contains("yard_log_capture::install_before_main!();")
}

/// Finds byte ranges of function bodies annotated with `#[ctor]`, `#[ctor(...)]`,
/// `#[ctor::ctor]`, or `#[ctor::ctor(...)]`.
fn ctor_fn_body_ranges(ns: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = ns.as_bytes();
    let len = bytes.len();
    let mut ranges = Vec::new();
    let mut pos = 0;

    while let Some(rel) = ns[pos..].find('#') {
        let attr_hash = pos + rel;
        let mut i = attr_hash + 1;
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b'[' {
            pos = attr_hash + 1;
            continue;
        }
        let Some(end_rel) = find_matching_delim(bytes, i, b'[', b']') else {
            break;
        };
        let inner: String = ns[i + 1..end_rel]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let is_ctor = inner == "ctor"
            || inner.starts_with("ctor(")
            || inner == "ctor::ctor"
            || inner.starts_with("ctor::ctor(");
        pos = end_rel + 1;
        if !is_ctor {
            continue;
        }

        // Skip any additional attributes and fn modifiers before `fn`.
        let mut cursor = end_rel + 1;
        loop {
            while cursor < len && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < len && bytes[cursor] == b'#' {
                let mut next = cursor + 1;
                while next < len && bytes[next].is_ascii_whitespace() {
                    next += 1;
                }
                if let Some(close) = find_matching_delim(bytes, next, b'[', b']') {
                    cursor = close + 1;
                    continue;
                }
            }
            break;
        }
        let Some(fn_offset) = ns[cursor..].find("fn") else {
            continue;
        };
        let fn_pos = cursor + fn_offset;
        if !is_word_boundary(bytes, fn_pos) || !is_word_end(bytes, fn_pos + 2) {
            continue;
        }
        let Some(brace_rel) = ns[fn_pos..].find('{') else {
            continue;
        };
        let brace = fn_pos + brace_rel;
        if let Some(close) = find_matching_delim(bytes, brace, b'{', b'}') {
            ranges.push(brace..close + 1);
            pos = close + 1;
        }
    }
    ranges
}

fn find_matching_delim(bytes: &[u8], start: usize, open: u8, close: u8) -> Option<usize> {
    if start >= bytes.len() || bytes[start] != open {
        return None;
    }
    let mut depth = 0usize;
    for (i, &b) in bytes.iter().enumerate().skip(start) {
        if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn has_non_ctor_set_logger(ns: &str) -> bool {
    let bytes = ns.as_bytes();
    let ctor_ranges = ctor_fn_body_ranges(ns);
    for needle in ["log::set_logger", "log::set_boxed_logger"] {
        let mut pos = 0;
        while let Some(rel) = ns[pos..].find(needle) {
            let start = pos + rel;
            let end = start + needle.len();
            if is_word_boundary(bytes, start)
                && is_word_end(bytes, end)
                && !ctor_ranges.iter().any(|r| r.contains(&start))
            {
                return true;
            }
            pos = end;
        }
    }
    false
}

fn contains_call(ns: &str, name: &str) -> bool {
    let bytes = ns.as_bytes();
    let mut pos = 0;
    while let Some(rel) = ns[pos..].find(name) {
        let start = pos + rel;
        let end = start + name.len();
        if is_word_boundary(bytes, start) && is_word_end(bytes, end) {
            let mut k = end;
            while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if k < bytes.len() && bytes[k] == b'(' {
                return true;
            }
        }
        pos = end;
    }
    false
}

fn uses_log_capture(ns: &str) -> bool {
    for fn_name in CAPTURE_FNS {
        let direct_test = format!("yard_test::{fn_name}");
        let logs_path = format!("yard_test::logs::{fn_name}");
        let direct_capture = format!("yard_log_capture::{fn_name}");
        if contains_call(ns, &direct_test)
            || contains_call(ns, &logs_path)
            || contains_call(ns, &direct_capture)
        {
            return true;
        }
    }

    let mut imported = BTreeSet::new();
    let mut pos = 0;
    while let Some(rel) = ns[pos..].find("use") {
        let use_pos = pos + rel;
        let bytes = ns.as_bytes();
        if !is_word_boundary(bytes, use_pos) || !is_word_end(bytes, use_pos + 3) {
            pos = use_pos + 3;
            continue;
        }
        let Some(semi_rel) = ns[use_pos + 3..].find(';') else {
            break;
        };
        let stmt = &ns[use_pos + 3..use_pos + 3 + semi_rel];
        let compact: String = stmt.chars().filter(|c| !c.is_whitespace()).collect();
        let rest = compact
            .strip_prefix("yard_test::")
            .or_else(|| compact.strip_prefix("yard_log_capture::"));
        if let Some(rest) = rest {
            if rest.contains('*') {
                for &fn_name in CAPTURE_FNS {
                    imported.insert(fn_name);
                }
            } else {
                for &fn_name in CAPTURE_FNS {
                    if contains_ident(stmt, fn_name) {
                        imported.insert(fn_name);
                    }
                }
            }
        }
        pos = use_pos + 3 + semi_rel + 1;
    }

    imported.into_iter().any(|name| contains_call(ns, name))
}

fn contains_ident(haystack: &str, ident: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut pos = 0;
    while let Some(rel) = haystack[pos..].find(ident) {
        let start = pos + rel;
        let end = start + ident.len();
        if is_word_boundary(bytes, start) && is_word_end(bytes, end) {
            return true;
        }
        pos = end;
    }
    false
}

/// Follows `mod <name>;` and `#[path = "..."] mod <name>;` one level relative to `rel`.
fn included_modules(repo: &Path, rel: &str, nc: &str) -> Vec<PathBuf> {
    let full = repo.join(rel);
    let Some(dir) = full.parent() else {
        return Vec::new();
    };
    let bytes = nc.as_bytes();
    let len = bytes.len();
    let mut found = Vec::new();
    let mut pos = 0;

    while let Some(offset) = nc[pos..].find("mod") {
        let mod_pos = pos + offset;
        pos = mod_pos + 3;
        if !is_word_boundary(bytes, mod_pos) || !is_word_end(bytes, mod_pos + 3) {
            continue;
        }
        let mut i = mod_pos + 3;
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < len && is_ident_char(bytes[i] as char) {
            i += 1;
        }
        if i == name_start {
            continue;
        }
        let name = &nc[name_start..i];
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b';' {
            continue;
        }

        // Check for an immediately preceding `#[path = "..."]` attribute.
        let before = nc[..mod_pos].trim_end();
        let path_override = before.rfind("#[").and_then(|hash_idx| {
            let attr = &before[hash_idx..];
            let close = find_matching_delim(attr.as_bytes(), 1, b'[', b']')?;
            if !before[hash_idx + close + 1..].trim().is_empty() {
                return None;
            }
            let inner = attr[2..close].trim();
            let rest = inner.strip_prefix("path")?.trim();
            let rest = rest.strip_prefix('=')?.trim();
            let rest = rest.strip_prefix('"')?;
            rest.strip_suffix('"')
        });

        if let Some(p) = path_override {
            let cand = dir.join(p);
            if cand.is_file() {
                found.push(cand);
            }
        } else {
            let direct = dir.join(format!("{name}.rs"));
            let mod_rs = dir.join(name).join("mod.rs");
            if direct.is_file() {
                found.push(direct);
            } else if mod_rs.is_file() {
                found.push(mod_rs);
            }
        }
    }
    found
}

fn check_file(repo: &Path, rel: &str) -> Vec<&'static str> {
    let Ok(raw) = fs::read_to_string(repo.join(rel)) else {
        return Vec::new();
    };
    let nc = strip_source(&raw, true);
    let ns = strip_source(&raw, false);
    if !has_gpui_test(&ns) {
        return Vec::new();
    }

    let mods = included_modules(repo, rel, &nc);
    let mut own_bad = has_non_ctor_set_logger(&ns);
    let mut uses_cap = uses_log_capture(&ns);

    for mpath in mods {
        if let Ok(mraw) = fs::read_to_string(&mpath) {
            let mns = strip_source(&mraw, false);
            if has_non_ctor_set_logger(&mns) {
                own_bad = true;
            }
            if uses_log_capture(&mns) {
                uses_cap = true;
            }
        }
    }

    let mut reasons = Vec::new();
    if own_bad {
        reasons.push("calls log::set_logger / log::set_boxed_logger outside #[ctor::ctor(...)]");
    }
    if uses_cap && !has_install_before_main(&ns) {
        reasons.push("uses yard_test or yard_log_capture capture_* without install_before_main!()");
    }
    reasons
}

#[test]
fn test_loggers_are_installed_before_main() {
    let repo = repository();
    let allow: BTreeSet<&str> = ALLOW.iter().map(|(path, _)| *path).collect();
    for (path, reason) in ALLOW {
        assert!(!reason.is_empty(), "ALLOW entry {path} must have a reason");
        assert!(
            repo.join(path).is_file(),
            "ALLOW entry {path} does not exist"
        );
    }

    let mut violations = Vec::new();
    for rel in collect_files(&repo) {
        if allow.contains(rel.as_str()) {
            continue;
        }
        let reasons = check_file(&repo, &rel);
        if !reasons.is_empty() {
            violations.push(format!("{rel}: {}", reasons.join("; ")));
        }
    }

    assert!(
        violations.is_empty(),
        "{} file(s) with #[gpui::test] do not install their logger before main:\n{}",
        violations.len(),
        violations.join("\n")
    );
}

#[test]
fn recognizes_yard_log_capture_and_install_before_main() {
    let direct = strip_source("fn t() { yard_log_capture::capture_logs(|_| {}); }", false);
    assert!(uses_log_capture(&direct));
    assert!(!has_install_before_main(&direct));

    let imported = strip_source(
        "use yard_log_capture::capture_trace;\nfn t() { capture_trace(|_| {}); }",
        false,
    );
    assert!(uses_log_capture(&imported));
    assert!(!has_install_before_main(&imported));

    let with_macro = strip_source(
        "yard_log_capture::install_before_main!();\nfn t() { yard_log_capture::capture_logs_on_all_threads(|_| {}); }",
        false,
    );
    assert!(uses_log_capture(&with_macro));
    assert!(has_install_before_main(&with_macro));

    let yard_test = strip_source(
        "yard_test::install_before_main!();\nfn t() { yard_test::capture_logs(|_| {}); }",
        false,
    );
    assert!(uses_log_capture(&yard_test));
    assert!(has_install_before_main(&yard_test));

    let plain = strip_source("fn t() { tracing::info!(\"ok\"); }", false);
    assert!(!uses_log_capture(&plain));
}
