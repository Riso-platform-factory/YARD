pub mod code_rules;

use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub fn repository() -> PathBuf {
    // Not canonicalized: on Windows that gives a `\\?\` path, and the paths
    // of `cargo metadata`, which are compared with this one, have none.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root exists")
        .to_path_buf()
}

/// Cargo resolves workspace globs, crate names, and dependency aliases for us.
pub fn metadata() -> Value {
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
        .expect("rule 5: cargo metadata runs");
    assert!(
        output.status.success(),
        "rule 5: cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("cargo metadata is JSON")
}

pub fn has_stage(folder: &Path) -> bool {
    let root = repository();
    !folder.starts_with(root.join("examples"))
        && (!folder.starts_with(root.join("app")) || folder.starts_with(root.join("app/yard")))
}

pub fn staged_crates() -> Vec<(String, PathBuf)> {
    let metadata = metadata();
    metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|package| {
            metadata["workspace_members"]
                .as_array()
                .unwrap()
                .contains(&package["id"])
        })
        .map(|package| {
            (
                package["name"].as_str().unwrap().to_owned(),
                Path::new(package["manifest_path"].as_str().unwrap())
                    .parent()
                    .unwrap()
                    .to_path_buf(),
            )
        })
        .filter(|(_, folder)| has_stage(folder))
        .collect()
}

pub fn root_files(name: &str, folder: &Path) -> Vec<PathBuf> {
    [
        "main.rs".to_owned(),
        "lib.rs".to_owned(),
        format!("{}.rs", name.replace('-', "_")),
        "dev.rs".to_owned(),
    ]
    .into_iter()
    .map(|name| folder.join("src").join(name))
    .filter(|path| path.is_file())
    .collect()
}

pub fn files_under(folder: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_under(&path, files);
        } else {
            files.push(path);
        }
    }
}

/// Test files have no stage.
pub fn is_test_file(path: &Path) -> bool {
    let name = path.file_name().unwrap().to_string_lossy();
    name == "tests.rs"
        || name == "testing.rs"
        || name.ends_with("_tests.rs")
        || path.components().any(|part| part.as_os_str() == "tests")
}

pub fn relative(path: &Path) -> String {
    path.strip_prefix(repository())
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

/// FNV-1a, 64 bit, of a file's bytes. In a text file, valid UTF-8 with no
/// NUL byte, each CRLF is read as LF, so that a Windows checkout, where git
/// writes CRLF, gives the same fingerprint. Other files are hashed as they are.
pub fn fingerprint(path: &Path) -> String {
    let bytes = fs::read(path).expect("the file can be read");
    let text = std::str::from_utf8(&bytes).is_ok() && !bytes.contains(&0);
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for (index, &byte) in bytes.iter().enumerate() {
        if text && byte == b'\r' && bytes.get(index + 1) == Some(&b'\n') {
            continue;
        }
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The parts outside `dev/`, as `<crate>/<module>`, each with its files.
pub fn parts_outside_dev() -> BTreeMap<String, BTreeMap<String, String>> {
    let mut parts: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (name, folder) in staged_crates() {
        let source = folder.join("src");
        let roots = root_files(&name, &folder);
        let entries = fs::read_dir(&source).expect("the crate has a src folder");
        for entry in entries.flatten() {
            let path = entry.path();
            let module = path.file_stem().unwrap().to_string_lossy().into_owned();
            if roots.contains(&path) || module == "dev" || is_test_file(&path) {
                continue;
            }
            let mut files = Vec::new();
            let module_file = source.join(format!("{module}.rs"));
            if module_file.is_file() {
                files.push(module_file);
            }
            files_under(&source.join(&module), &mut files);
            let part = format!("{name}/{module}");
            let listed = parts.entry(part).or_default();
            for file in files.iter().filter(|file| !is_test_file(file)) {
                listed.insert(relative(file), fingerprint(file));
            }
        }
    }
    parts.retain(|_, files| !files.is_empty());
    parts
}

/// Keep strings whole and discard comments so layout cannot hide root items.
pub fn tokens(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut result = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
        } else if chars[i..].starts_with(&['/', '/']) {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if chars[i..].starts_with(&['/', '*']) {
            i += 2;
            let mut depth = 1;
            while i < chars.len() && depth > 0 {
                if chars[i..].starts_with(&['/', '*']) {
                    depth += 1;
                    i += 2;
                } else if chars[i..].starts_with(&['*', '/']) {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        } else {
            let start = i;
            i += 1;
            if chars[start] == '"' {
                while i < chars.len() {
                    if chars[i] == '\\' {
                        i += 2;
                    } else if chars[i] == '"' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
            } else if chars[start].is_alphanumeric() || chars[start] == '_' {
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
            }
            result.push(chars[start..i.min(chars.len())].iter().collect());
        }
    }
    result
}

/// Consume a balanced attribute, use group, or main body.
pub fn through_group(words: &[String], start: usize, open: &str, close: &str) -> usize {
    let mut depth = 0;
    for (index, word) in words.iter().enumerate().skip(start) {
        if word == open {
            depth += 1;
        }
        if word == close {
            depth -= 1;
            if depth == 0 {
                return index + 1;
            }
        }
    }
    words.len()
}
