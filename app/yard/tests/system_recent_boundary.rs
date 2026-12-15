//! Source boundary check for `documents` (#70):
//! no YARD source file may call GPUI's `add_recent_document` or any platform
//! system recent-documents API while system recents are deferred
//! (`TODO(documents-system-recents)`).
//! https://github.com/Riso-platform-factory/YARD/issues/57

use std::{
    fs,
    path::{Path, PathBuf},
};

const FORBIDDEN_IDENTIFIERS: &[&str] = &[
    "add_recent_document",
    "noteNewRecentDocument",
    "noteNewRecentDocumentURL",
    "clearRecentDocuments",
    "recentDocumentURLs",
    "SHAddToRecentDocs",
    "ICustomDestinationList",
    "IApplicationDocumentLists",
    "GtkRecentManager",
    "gtk_recent_manager_get_default",
    "gtk_recent_manager_add_item",
    "gtk_recent_manager_add_full",
    "gtk_recent_manager_purge_items",
];

const FORBIDDEN_STRING_SUBSTRINGS: &[&str] = &["recently-used.xbel"];

const SOURCE_ROOTS: &[&str] = &["crates", "extensions", "examples", "tooling", "app"];

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root exists")
        .to_path_buf()
}

fn is_test_file(path: &Path) -> bool {
    let name = path.file_name().unwrap().to_string_lossy();
    name == "tests.rs"
        || name == "testing.rs"
        || name.ends_with("_tests.rs")
        || path.components().any(|part| part.as_os_str() == "tests")
}

fn collect_rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "target") {
                continue;
            }
            collect_rust_sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") && !is_test_file(&path) {
            out.push(path);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Violation {
    file: String,
    line: usize,
    symbol: &'static str,
}

fn scan_source(file: &str, source: &str) -> Vec<Violation> {
    let bytes = source.as_bytes();
    let mut violations = Vec::new();
    let mut i = 0;
    let mut line = 1usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        // Line comment: // ...
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Nested block comment: /* ... */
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
        // Raw string literal: r#"..."# / br#"..."# / cr#"..."#
        if let Some((start_line, content, next)) = parse_raw_string(bytes, i, &mut line) {
            check_string_literal(file, start_line, content, &mut violations);
            i = next;
            continue;
        }
        // Normal / byte / C string literal: "..." / b"..." / c"..."
        if b == b'"' || ((b == b'b' || b == b'c') && i + 1 < bytes.len() && bytes[i + 1] == b'"') {
            let start_line = line;
            let content_start = if b == b'"' { i + 1 } else { i + 2 };
            i = content_start;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    if bytes[i + 1] == b'\n' {
                        line += 1;
                    }
                    i += 2;
                } else if bytes[i] == b'"' {
                    let content = &source[content_start..i];
                    check_string_literal(file, start_line, content, &mut violations);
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
        // Char literal (distinguish from lifetimes like `'static`): `'a'`, `'\''`, `b'a'`
        if (b == b'\'' || (b == b'b' && i + 1 < bytes.len() && bytes[i + 1] == b'\''))
            && let Some(next) = skip_char_literal(bytes, i)
        {
            i = next;
            continue;
        }
        // Identifier
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = &source[start..i];
            if let Some(&symbol) = FORBIDDEN_IDENTIFIERS
                .iter()
                .find(|&&forbidden| ident == forbidden)
            {
                violations.push(Violation {
                    file: file.to_owned(),
                    line,
                    symbol,
                });
            }
            continue;
        }
        i += 1;
    }

    violations
}

fn parse_raw_string<'a>(
    bytes: &'a [u8],
    start: usize,
    line: &mut usize,
) -> Option<(usize, &'a str, usize)> {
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
    let start_line = *line;
    let content_start = i;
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
                let content = std::str::from_utf8(&bytes[content_start..i]).unwrap_or_default();
                return Some((start_line, content, close));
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

fn check_string_literal(file: &str, line: usize, content: &str, violations: &mut Vec<Violation>) {
    for &forbidden in FORBIDDEN_STRING_SUBSTRINGS {
        if content.contains(forbidden) {
            violations.push(Violation {
                file: file.to_owned(),
                line,
                symbol: forbidden,
            });
        }
    }
}

#[test]
fn no_yard_source_calls_system_recent_document_apis() {
    let root = repository();
    let mut files = Vec::new();
    for dir in SOURCE_ROOTS {
        collect_rust_sources(&root.join(dir), &mut files);
    }
    files.sort();
    assert!(
        !files.is_empty(),
        "source scan must find YARD Rust source files under {SOURCE_ROOTS:?}"
    );

    let mut violations = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {rel}: {error}"));
        violations.extend(scan_source(&rel, &source));
    }

    assert!(
        violations.is_empty(),
        "YARD sources must not call system recent-document APIs in this slice: {violations:#?}"
    );
}

#[test]
fn scanner_detects_direct_calls_and_ignores_comments() {
    let sample = r##"
        // add_recent_document in a line comment is ignored
        /* SHAddToRecentDocs and "recently-used.xbel" in a block comment are ignored */
        fn bad(cx: &mut App, path: &Path) {
            cx.add_recent_document(path);
            let _ = SHAddToRecentDocs(0, std::ptr::null());
            let _ = "share/recently-used.xbel";
            let _ = r#"~/.local/share/recently-used.xbel"#;
        }
    "##;
    let found = scan_source("sample.rs", sample);
    let symbols: Vec<&str> = found.iter().map(|v| v.symbol).collect();
    assert_eq!(
        symbols,
        vec![
            "add_recent_document",
            "SHAddToRecentDocs",
            "recently-used.xbel",
            "recently-used.xbel",
        ]
    );
}
