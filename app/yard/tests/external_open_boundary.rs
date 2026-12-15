//! Build-boundary check for `external_open` (#20):
//! the headless test recorder (`ExternalOpenCall`, `ExternalOpenCalls`,
//! `take_external_open_calls`, and recorder dispatch/registration) must be
//! gated behind `feature = "test-support"`, never `debug_assertions`, so
//! production-stage builds without `test-support` do not compile it.

use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const RECORDER_SYMBOLS: &[&str] = &[
    "ExternalOpenCall",
    "ExternalOpenCalls",
    "take_external_open_calls",
];

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root exists")
        .to_path_buf()
}

#[derive(Debug, PartialEq, Eq)]
struct Violation {
    file: String,
    line: usize,
    reason: String,
}

#[derive(Clone, Debug)]
struct CfgAttr {
    line: usize,
    body: String,
}

impl CfgAttr {
    fn normalized(&self) -> String {
        self.body
            .chars()
            .filter(|ch| !ch.is_ascii_whitespace())
            .collect()
    }

    fn mentions_debug_assertions(&self) -> bool {
        contains_ident(&self.body, "debug_assertions")
    }

    fn requires_test_support(&self) -> bool {
        let norm = self.normalized();
        let needle = r#"feature="test-support""#;
        // Walk the normalized cfg expression and ensure `feature="test-support"`
        // appears outside any `not(...)` predicate.
        let bytes = norm.as_bytes();
        let mut not_depth = 0usize;
        let mut paren_stack: Vec<bool> = Vec::new();
        let mut i = 0usize;
        while i < bytes.len() {
            if norm[i..].starts_with("not(")
                && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
            {
                not_depth += 1;
                paren_stack.push(true);
                i += 4;
                continue;
            }
            if bytes[i] == b'(' {
                paren_stack.push(false);
                i += 1;
                continue;
            }
            if bytes[i] == b')' {
                if paren_stack.pop() == Some(true) {
                    not_depth = not_depth.saturating_sub(1);
                }
                i += 1;
                continue;
            }
            if not_depth == 0 && norm[i..].starts_with(needle) {
                return true;
            }
            i += 1;
        }
        false
    }
}

fn contains_ident(text: &str, needle: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if &text[start..i] == needle {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

fn skip_raw_string(bytes: &[u8], start: usize, line: &mut usize) -> Option<usize> {
    let mut i = start;
    if bytes[i] == b'b' || bytes[i] == b'c' {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'r' {
        return None;
    }
    i += 1;
    let mut hashes = 0usize;
    while i < bytes.len() && bytes[i] == b'#' {
        hashes += 1;
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'"' {
        return None;
    }
    i += 1;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            *line += 1;
            i += 1;
            continue;
        }
        if bytes[i] == b'"' {
            let mut close = i + 1;
            let mut matched = 0;
            while matched < hashes && close < bytes.len() && bytes[close] == b'#' {
                matched += 1;
                close += 1;
            }
            if matched == hashes {
                return Some(close);
            }
        }
        i += 1;
    }
    None
}

fn skip_char_literal(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = if bytes[start] == b'b' {
        start + 1
    } else {
        start
    };
    if i >= bytes.len() || bytes[i] != b'\'' {
        return None;
    }
    i += 1;
    if i >= bytes.len() {
        return None;
    }
    if bytes[i] == b'\\' {
        i += 2;
        while i < bytes.len() && bytes[i] != b'\'' && bytes[i] != b'\n' {
            i += 1;
        }
    } else {
        let s = std::str::from_utf8(&bytes[i..]).ok()?;
        let ch = s.chars().next()?;
        if ch == '\'' || ch == '\n' {
            return None;
        }
        i += ch.len_utf8();
    }
    (i < bytes.len() && bytes[i] == b'\'').then_some(i + 1)
}

fn parse_attribute(
    source: &str,
    start: usize,
    line: &mut usize,
) -> Option<(Option<CfgAttr>, usize)> {
    let bytes = source.as_bytes();
    if bytes[start] != b'#' {
        return None;
    }
    let attr_line = *line;
    let mut i = start + 1;
    if i < bytes.len() && bytes[i] == b'!' {
        i += 1;
    }
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        if bytes[i] == b'\n' {
            *line += 1;
        }
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'[' {
        return None;
    }
    i += 1;
    let body_start = i;
    let mut depth = 1usize;
    while i < bytes.len() && depth > 0 {
        match bytes[i] {
            b'\n' => {
                *line += 1;
                i += 1;
            }
            b'"' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        if bytes[i + 1] == b'\n' {
                            *line += 1;
                        }
                        i += 2;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        if bytes[i] == b'\n' {
                            *line += 1;
                        }
                        i += 1;
                    }
                }
            }
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    let body_end = i.saturating_sub(1);
    let inner = source[body_start..body_end].trim();
    let cfg = inner
        .strip_prefix("cfg")
        .map(str::trim_start)
        .and_then(|rest| rest.strip_prefix('('))
        .and_then(|rest| rest.strip_suffix(')'))
        .map(|body| CfgAttr {
            line: attr_line,
            body: body.trim().to_owned(),
        });
    Some((cfg, i))
}

struct ScanResult {
    recorder_hits: usize,
    violations: Vec<Violation>,
}

fn scan_recorder_gates(
    file: &str,
    source: &str,
    forbid_any_debug_assertions_cfg: bool,
) -> ScanResult {
    let bytes = source.as_bytes();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut pending_cfgs: Vec<CfgAttr> = Vec::new();
    let mut scope_cfgs: Vec<Vec<CfgAttr>> = Vec::new();
    let mut recorder_hits = 0usize;
    let mut violations = Vec::new();

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comment.
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Nested block comment.
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'\n' {
                    line += 1;
                    i += 1;
                } else if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        // Raw string literal.
        if let Some(next) = skip_raw_string(bytes, i, &mut line) {
            i = next;
            continue;
        }
        // Normal / byte / C string literal.
        if b == b'"' || ((b == b'b' || b == b'c') && i + 1 < bytes.len() && bytes[i + 1] == b'"') {
            i = if b == b'"' { i + 1 } else { i + 2 };
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    if bytes[i + 1] == b'\n' {
                        line += 1;
                    }
                    i += 2;
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    if bytes[i] == b'\n' {
                        line += 1;
                    }
                    i += 1;
                }
            }
            continue;
        }
        // Char literal.
        if (b == b'\'' || (b == b'b' && i + 1 < bytes.len() && bytes[i + 1] == b'\''))
            && let Some(next) = skip_char_literal(bytes, i)
        {
            i = next;
            continue;
        }
        // Attributes (`#[...]` / `#![...]`).
        if b == b'#'
            && let Some((cfg, next)) = parse_attribute(source, i, &mut line)
        {
            if let Some(cfg) = cfg {
                if forbid_any_debug_assertions_cfg && cfg.mentions_debug_assertions() {
                    violations.push(Violation {
                        file: file.to_owned(),
                        line: cfg.line,
                        reason: format!(
                            "cfg({}) uses debug_assertions; external-open recorder must be gated by feature = \"test-support\"",
                            cfg.body
                        ),
                    });
                }
                pending_cfgs.push(cfg);
            }
            i = next;
            continue;
        }
        if b == b'{' {
            scope_cfgs.push(std::mem::take(&mut pending_cfgs));
            i += 1;
            continue;
        }
        if b == b'}' {
            scope_cfgs.pop();
            pending_cfgs.clear();
            i += 1;
            continue;
        }
        if b == b';' {
            pending_cfgs.clear();
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = &source[start..i];
            if RECORDER_SYMBOLS.contains(&ident) {
                recorder_hits += 1;
                let effective: Vec<&CfgAttr> = scope_cfgs
                    .iter()
                    .flat_map(|cfgs| cfgs.iter())
                    .chain(pending_cfgs.iter())
                    .collect();
                for cfg in &effective {
                    if cfg.mentions_debug_assertions() {
                        violations.push(Violation {
                            file: file.to_owned(),
                            line,
                            reason: format!(
                                "`{ident}` is gated by cfg({}) at line {}, which compiles in debug builds without `test-support`",
                                cfg.body, cfg.line
                            ),
                        });
                    }
                }
                if !effective.iter().any(|cfg| cfg.requires_test_support()) {
                    let gates: Vec<&str> = effective.iter().map(|c| c.body.as_str()).collect();
                    violations.push(Violation {
                        file: file.to_owned(),
                        line,
                        reason: format!(
                            "`{ident}` is not gated by feature = \"test-support\" (active cfgs: {gates:?})"
                        ),
                    });
                }
            }
            continue;
        }
        i += 1;
    }

    ScanResult {
        recorder_hits,
        violations,
    }
}

fn expand_feature(
    features: &BTreeMap<String, Vec<String>>,
    name: &str,
    visited: &mut BTreeSet<String>,
) {
    if !visited.insert(name.to_owned()) {
        return;
    }
    if let Some(entries) = features.get(name) {
        for entry in entries {
            if features.contains_key(entry) {
                expand_feature(features, entry, visited);
            }
        }
    }
}

#[test]
fn external_open_recorder_is_gated_by_test_support_not_debug_assertions() {
    let root = repository();

    let external_open_rel = "crates/yard_shell/src/external_open.rs";
    let external_open_src = fs::read_to_string(root.join(external_open_rel))
        .unwrap_or_else(|err| panic!("failed to read {external_open_rel}: {err}"));
    let external_open_scan = scan_recorder_gates(external_open_rel, &external_open_src, true);
    assert!(
        external_open_scan.recorder_hits > 0,
        "expected recorder symbols ({RECORDER_SYMBOLS:?}) in {external_open_rel}"
    );

    let shell_rel = "crates/yard_shell/src/shell.rs";
    let shell_src = fs::read_to_string(root.join(shell_rel))
        .unwrap_or_else(|err| panic!("failed to read {shell_rel}: {err}"));
    let shell_scan = scan_recorder_gates(shell_rel, &shell_src, false);

    let mut violations = external_open_scan.violations;
    violations.extend(shell_scan.violations);
    assert!(
        violations.is_empty(),
        "external-open recorder must only compile with feature = \"test-support\" (never debug_assertions):\n{violations:#?}"
    );
}

#[test]
fn yard_shell_test_support_feature_is_opt_in_only() {
    let output = std::process::Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--offline",
            "--no-deps",
        ])
        .current_dir(repository())
        .output()
        .expect("cargo metadata runs");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).expect("cargo metadata is JSON");
    let packages = metadata["packages"].as_array().unwrap();

    let yard_shell = packages
        .iter()
        .find(|pkg| pkg["name"] == "yard_shell")
        .expect("yard_shell workspace package exists");
    let features: BTreeMap<String, Vec<String>> = yard_shell["features"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                v.as_array()
                    .unwrap()
                    .iter()
                    .map(|item| item.as_str().unwrap().to_owned())
                    .collect(),
            )
        })
        .collect();
    assert!(
        features.contains_key("test-support"),
        "yard_shell must define a `test-support` feature"
    );
    for feature in ["default", "dev"] {
        let mut expanded = BTreeSet::new();
        expand_feature(&features, feature, &mut expanded);
        assert!(
            !expanded.contains("test-support"),
            "yard_shell feature `{feature}` must not enable `test-support` (expanded: {expanded:?})"
        );
    }

    let yard = packages
        .iter()
        .find(|pkg| pkg["name"] == "yard")
        .expect("yard workspace package exists");
    let yard_shell_dep = yard["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|dep| dep["name"] == "yard_shell" && dep["kind"].is_null())
        .expect("yard depends on yard_shell as a normal dependency");
    assert_eq!(
        yard_shell_dep["uses_default_features"], false,
        "yard must depend on yard_shell with default-features = false"
    );
    let enabled: Vec<&str> = yard_shell_dep["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap())
        .collect();
    assert!(
        !enabled.contains(&"test-support"),
        "yard normal dependency on yard_shell must not enable `test-support` (features: {enabled:?})"
    );
}

#[test]
fn scanner_catches_debug_assertions_and_accepts_test_support() {
    let bad_external_open = r#"
        #[cfg(any(test, debug_assertions, feature = "test-support"))]
        pub enum ExternalOpenCall { Reveal(PathBuf), Open(PathBuf) }

        fn record(cx: &App) {
            #[cfg(any(test, debug_assertions, feature = "test-support"))]
            if cx.is_test() {
                cx.global::<ExternalOpenCalls>();
            }
        }
    "#;
    let bad_scan = scan_recorder_gates("external_open.rs", bad_external_open, true);
    assert!(
        !bad_scan.violations.is_empty(),
        "scanner must reject debug_assertions gates on recorder items"
    );

    let ungated = r#"
        fn init(cx: &mut App) {
            cx.default_global::<ExternalOpenCalls>();
        }
    "#;
    let ungated_scan = scan_recorder_gates("shell.rs", ungated, false);
    assert_eq!(
        ungated_scan.violations.len(),
        1,
        "scanner must reject ungated ExternalOpenCalls: {:#?}",
        ungated_scan.violations
    );

    let negated = r#"
        #[cfg(not(feature = "test-support"))]
        fn wrong(cx: &mut App) {
            cx.default_global::<ExternalOpenCalls>();
        }
    "#;
    let negated_scan = scan_recorder_gates("shell.rs", negated, false);
    assert_eq!(
        negated_scan.violations.len(),
        1,
        "scanner must reject not(feature = \"test-support\"): {:#?}",
        negated_scan.violations
    );

    let good_external_open = r#"
        // debug_assertions in a comment is ignored.
        #[cfg(feature = "test-support")]
        pub enum ExternalOpenCall { Reveal(PathBuf), Open(PathBuf) }

        #[cfg(any(test, feature = "test-support"))]
        pub(crate) struct ExternalOpenCalls;

        #[cfg(feature = "test-support")]
        pub fn take_external_open_calls(cx: &App) -> Vec<ExternalOpenCall> {
            let _ = cx.try_global::<ExternalOpenCalls>();
            Vec::new()
        }

        fn record(cx: &App) {
            #[cfg(feature = "test-support")]
            if cx.is_test() {
                cx.global::<ExternalOpenCalls>();
            }
        }
    "#;
    let good_scan = scan_recorder_gates("external_open.rs", good_external_open, true);
    assert_eq!(good_scan.violations, Vec::new());
    assert!(good_scan.recorder_hits >= 5);

    let good_shell = r#"
        #[cfg(any(debug_assertions, feature = "test-support"))]
        mod debug;

        fn new_for_startup(cx: &mut App) {
            #[cfg(feature = "test-support")]
            if cx.is_test() {
                cx.default_global::<crate::external_open::ExternalOpenCalls>();
            }
        }
    "#;
    let good_shell_scan = scan_recorder_gates("shell.rs", good_shell, false);
    assert_eq!(good_shell_scan.violations, Vec::new());
    assert_eq!(good_shell_scan.recorder_hits, 1);
}
