use std::{
    fs,
    path::{Path, PathBuf},
};

fn is_test_file(path: &Path) -> bool {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if file_name == "tests.rs" || file_name.ends_with("_tests.rs") || file_name == "testing.rs" {
        return true;
    }
    path.components()
        .any(|component| component.as_os_str() == "tests")
}

fn collect_production_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read directory") {
        let path = entry.expect("directory entry").path();
        let rel = path.strip_prefix(root).expect("relative path");
        if rel == Path::new("dev") || rel == Path::new("dev.rs") {
            continue;
        }
        if path.is_dir() {
            collect_production_files(root, &path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") && !is_test_file(rel) {
            out.push(path);
        }
    }
}

#[test]
fn production_files_do_not_check_debug_assertions() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_production_files(&src, &src, &mut files);
    assert!(
        !files.is_empty(),
        "expected production source files under {}",
        src.display()
    );
    files.sort();
    let mut offenders = Vec::new();
    for path in files {
        let text = fs::read_to_string(&path).expect("read source file");
        for (index, line) in text.lines().enumerate() {
            if line.contains("debug_assertions") {
                let rel = path.strip_prefix(&src).expect("relative path");
                offenders.push(format!(
                    "src/{}:{}: {}",
                    rel.display(),
                    index + 1,
                    line.trim()
                ));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "production files of yard_ui must not check debug_assertions:\n{}",
        offenders.join("\n")
    );
}
