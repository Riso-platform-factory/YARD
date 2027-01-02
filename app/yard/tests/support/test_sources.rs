use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

pub fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root exists")
        .to_path_buf()
}

/// Strips comments and optionally replaces string/char literal contents with empty
/// quotes so plain-text checks ignore comments and string text while preserving offsets
/// of code outside literals.
pub fn strip_source(src: &str, keep_strings: bool) -> String {
    let bytes = src.as_bytes();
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
        let prev_is_ident = i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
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
                        let raw = &src[i..end];
                        if keep_strings {
                            out.push_str(raw);
                        } else {
                            out.push_str("\"\"");
                            for _ in raw.bytes().filter(|&b| b == b'\n') {
                                out.push('\n');
                            }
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
                if let Some(rel_end) = src[i + 2..].find('\'')
                    && rel_end <= 10
                {
                    let end = i + 2 + rel_end + 1;
                    if keep_strings {
                        out.push_str(&src[i..end]);
                    } else {
                        out.push_str("''");
                    }
                    i = end;
                    continue;
                }
            } else if i + 2 < len && bytes[i + 2] == b'\'' {
                if keep_strings {
                    out.push_str(&src[i..i + 3]);
                } else {
                    out.push_str("''");
                }
                i += 3;
                continue;
            } else if let Some(ch) = src[i + 1..].chars().next() {
                let end = i + 1 + ch.len_utf8();
                if end < len && bytes[end] == b'\'' {
                    if keep_strings {
                        out.push_str(&src[i..end + 1]);
                    } else {
                        out.push_str("''");
                    }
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
            let lit = &src[i..j];
            if keep_strings {
                out.push_str(lit);
            } else {
                out.push_str("\"\"");
                for _ in lit.bytes().filter(|&b| b == b'\n') {
                    out.push('\n');
                }
            }
            i = j;
            continue;
        }
        let ch = src[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn collect_files(repo: &Path) -> BTreeSet<String> {
    fn walk(dir: &Path, repo: &Path, out: &mut BTreeSet<String>) {
        for entry in
            fs::read_dir(dir).unwrap_or_else(|error| panic!("read {}: {error}", dir.display()))
        {
            let path = entry.expect("read test source entry").path();
            if path.is_dir() {
                walk(&path, repo, out);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                let relative = path.strip_prefix(repo).expect("source inside repository");
                let name = path.file_name().and_then(|name| name.to_str()).unwrap();
                let in_tests = relative
                    .components()
                    .any(|part| part.as_os_str() == "tests");
                if in_tests
                    || name == "tests.rs"
                    || name.ends_with("_tests.rs")
                    || relative.starts_with("examples")
                    || relative.starts_with("tooling")
                {
                    out.insert(relative.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    let mut files = BTreeSet::new();
    for base in ["crates", "extensions", "examples", "app", "tooling"] {
        walk(&repo.join(base), repo, &mut files);
    }
    files
}
