use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root exists")
        .to_path_buf()
}

fn zed_icons_commit(lockfile: &str) -> Option<&str> {
    const ZED_GIT_PREFIX: &str = "git+https://github.com/zed-industries/zed";

    fn check<'a>(name: Option<&str>, source: Option<&'a str>) -> Option<&'a str> {
        if name != Some("icons") {
            return None;
        }
        let source = source?;
        if !source.starts_with(ZED_GIT_PREFIX) {
            return None;
        }
        let (_, commit) = source.rsplit_once('#')?;
        (commit.len() >= 7 && commit.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(commit)
    }

    let mut in_package = false;
    let mut name = None;
    let mut source = None;

    for raw_line in lockfile.lines() {
        let line = raw_line.trim();
        if line == "[[package]]" {
            if in_package && let Some(commit) = check(name, source) {
                return Some(commit);
            }
            in_package = true;
            name = None;
            source = None;
        } else if line.starts_with('[') {
            if in_package && let Some(commit) = check(name, source) {
                return Some(commit);
            }
            in_package = false;
        } else if in_package {
            if let Some(value) = line.strip_prefix("name = ") {
                name = value.strip_prefix('"').and_then(|s| s.strip_suffix('"'));
            } else if let Some(value) = line.strip_prefix("source = ") {
                source = value.strip_prefix('"').and_then(|s| s.strip_suffix('"'));
            }
        }
    }

    if in_package {
        return check(name, source);
    }
    None
}

fn non_empty_env(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn cargo_home() -> PathBuf {
    if let Some(dir) = non_empty_env("CARGO_HOME") {
        return dir;
    }
    let home = env::home_dir()
        .filter(|path| !path.as_os_str().is_empty())
        .or_else(|| non_empty_env("HOME"))
        .or_else(|| non_empty_env("USERPROFILE"))
        .expect(
            "could not determine Cargo home: CARGO_HOME, std::env::home_dir(), HOME, and USERPROFILE are all unset",
        );
    home.join(".cargo")
}

fn find_zed_icons_dir(cargo_home: &Path, commit: &str) -> Result<PathBuf, String> {
    let short = &commit[..7];
    let checkouts = cargo_home.join("git").join("checkouts");
    let pattern = checkouts
        .join("zed-*")
        .join(short)
        .join("assets")
        .join("icons");

    let entries = fs::read_dir(&checkouts).map_err(|err| {
        format!(
            "Zed icons checkout not found: looked in {} for {} ({err})",
            checkouts.display(),
            pattern.display()
        )
    })?;

    let mut zed_dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("zed-"))
        })
        .collect();
    zed_dirs.sort();

    let mut checked = Vec::new();
    for zed_dir in zed_dirs {
        let candidate = zed_dir.join(short).join("assets").join("icons");
        if candidate.is_dir() {
            return Ok(candidate);
        }
        checked.push(candidate.display().to_string());
    }

    if checked.is_empty() {
        Err(format!(
            "Zed icons checkout not found: looked in {} for {} (no `zed-*` checkout directory)",
            checkouts.display(),
            pattern.display()
        ))
    } else {
        Err(format!(
            "Zed icons checkout not found: looked in {} for {} (checked: {})",
            checkouts.display(),
            pattern.display(),
            checked.join(", ")
        ))
    }
}

fn zed_icons_dir() -> PathBuf {
    let lock_path = repository().join("Cargo.lock");
    let lockfile = fs::read_to_string(&lock_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", lock_path.display()));
    let commit = zed_icons_commit(&lockfile).unwrap_or_else(|| {
        panic!(
            "Zed's `icons` package (source starting with git+https://github.com/zed-industries/zed#<commit>) not found in {}",
            lock_path.display()
        )
    });
    find_zed_icons_dir(&cargo_home(), commit).unwrap_or_else(|message| panic!("{message}"))
}

fn strip_crlf(bytes: &[u8]) -> Vec<u8> {
    let mut normalized = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\r' && bytes.get(index + 1) == Some(&b'\n') {
            normalized.push(b'\n');
            index += 2;
        } else {
            normalized.push(bytes[index]);
            index += 1;
        }
    }
    normalized
}

fn has_crlf(bytes: &[u8]) -> bool {
    bytes.windows(2).any(|pair| pair == b"\r\n")
}

fn svg_mismatch(name: &str, yard_bytes: &[u8], zed_bytes: &[u8]) -> Option<String> {
    if yard_bytes == zed_bytes {
        return None;
    }
    if strip_crlf(yard_bytes) == strip_crlf(zed_bytes) {
        let detail = match (has_crlf(yard_bytes), has_crlf(zed_bytes)) {
            (true, false) => "YARD file has CRLF while Zed's has LF",
            (false, true) => "YARD file has LF while Zed's checkout has CRLF",
            _ => "CRLF vs LF line endings",
        };
        Some(format!(
            "{name}: differs from Zed's assets/icons/{name} only in CRLF line endings ({detail})"
        ))
    } else {
        Some(format!(
            "{name}: bytes differ from Zed's assets/icons/{name}"
        ))
    }
}

#[test]
fn lockfile_checkout_lookup_and_crlf_diagnostics_report_clearly() {
    let lockfile = concat!(
        "[[package]]\r\n",
        "name = \"icons\"\r\n",
        "version = \"0.1.0\"\r\n",
        "source = \"registry+https://github.com/rust-lang/crates.io-index\"\r\n",
        "\r\n",
        "[[package]]\r\n",
        "name = \"icons\"\r\n",
        "version = \"0.1.0\"\r\n",
        "source = \"git+https://github.com/zed-industries/zed?rev=ddb90e5#ddb90e5e89d346f21847281727e1644b8bb2cc37\"\r\n",
    );
    assert_eq!(
        zed_icons_commit(lockfile),
        Some("ddb90e5e89d346f21847281727e1644b8bb2cc37")
    );

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let temp_home = TempDir(env::temp_dir().join(format!(
        "yard-icon-assets-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    )));
    let expected_checkouts = temp_home.0.join("git").join("checkouts");
    let missing_err =
        find_zed_icons_dir(&temp_home.0, "ddb90e5e89d346f21847281727e1644b8bb2cc37").unwrap_err();
    assert!(
        missing_err.contains(&expected_checkouts.display().to_string())
            && missing_err.contains("ddb90e5"),
        "missing checkout error must say where it looked: {missing_err}"
    );

    let wrong_rev = expected_checkouts
        .join("zed-a70e2ad075855582")
        .join("0000000")
        .join("assets")
        .join("icons");
    fs::create_dir_all(&wrong_rev).unwrap();
    let wrong_rev_err =
        find_zed_icons_dir(&temp_home.0, "ddb90e5e89d346f21847281727e1644b8bb2cc37").unwrap_err();
    let expected_candidate = expected_checkouts
        .join("zed-a70e2ad075855582")
        .join("ddb90e5")
        .join("assets")
        .join("icons");
    assert!(
        wrong_rev_err.contains(&expected_candidate.display().to_string()),
        "wrong-revision error must name the checked candidate path: {wrong_rev_err}"
    );

    fs::create_dir_all(&expected_candidate).unwrap();
    assert_eq!(
        find_zed_icons_dir(&temp_home.0, "ddb90e5e89d346f21847281727e1644b8bb2cc37").unwrap(),
        expected_candidate
    );

    assert_eq!(svg_mismatch("check.svg", b"<svg/>\n", b"<svg/>\n"), None);
    for (yard, zed) in [
        (&b"<svg>\r\n</svg>\r\n"[..], &b"<svg>\n</svg>\n"[..]),
        (&b"<svg>\n</svg>\n"[..], &b"<svg>\r\n</svg>\r\n"[..]),
    ] {
        let crlf_msg =
            svg_mismatch("check.svg", yard, zed).expect("CRLF vs LF must still fail byte check");
        assert!(
            crlf_msg.contains("CRLF"),
            "line-ending-only mismatch must mention CRLF: {crlf_msg}"
        );
    }
    let content_msg = svg_mismatch("check.svg", b"<svg id='a'/>\n", b"<svg id='b'/>\n")
        .expect("content difference must fail");
    assert!(
        !content_msg.contains("CRLF"),
        "content mismatch must not claim CRLF-only difference: {content_msg}"
    );
}

#[test]
fn bundled_icon_assets_match_zed_at_the_pin() {
    let yard_icons = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icons");
    let zed_icons = zed_icons_dir();

    let mut svgs: Vec<PathBuf> = fs::read_dir(&yard_icons)
        .expect("yard_ui assets/icons directory exists")
        .map(|entry| entry.expect("read assets/icons entry").path())
        .filter(|path| {
            path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("svg")
        })
        .collect();
    svgs.sort();
    assert!(
        !svgs.is_empty(),
        "expected bundled SVGs in {}",
        yard_icons.display()
    );

    let mut mismatches = Vec::new();
    for yard_path in svgs {
        let file_name = yard_path.file_name().expect("SVG file name");
        let zed_path = zed_icons.join(file_name);
        let name = file_name.to_string_lossy();
        if !zed_path.is_file() {
            mismatches.push(format!(
                "{name}: no file of this name in Zed's assets/icons ({})",
                zed_icons.display()
            ));
            continue;
        }
        let yard_bytes = fs::read(&yard_path).expect("read yard SVG");
        let zed_bytes = fs::read(&zed_path).expect("read Zed SVG");
        if let Some(mismatch) = svg_mismatch(&name, &yard_bytes, &zed_bytes) {
            mismatches.push(mismatch);
        }
    }

    assert!(
        mismatches.is_empty(),
        "yard_ui icon assets must match Zed byte for byte at the pin:\n{}",
        mismatches.join("\n")
    );
}
