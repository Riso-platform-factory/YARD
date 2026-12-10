#![cfg(feature = "dev")]

//! Contract check for the left chevron added in `date-pickers` (#75 part A):
//! `IconName::ChevronLeft` must serve Zed's `assets/icons/chevron_left.svg` at
//! the pinned Zed commit in `Cargo.lock`, replacing the Lucide glyph.

use gpui::AssetSource;
use std::{
    env, fs,
    path::{Path, PathBuf},
};
use yard_ui::{Assets, IconId, IconName};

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

fn cargo_home() -> PathBuf {
    if let Some(dir) = env::var_os("CARGO_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(dir);
    }
    let home = env::home_dir()
        .filter(|path| !path.as_os_str().is_empty())
        .or_else(|| {
            env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            env::var_os("USERPROFILE")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .expect("CARGO_HOME or home directory must be set");
    home.join(".cargo")
}

fn zed_chevron_left_bytes() -> Vec<u8> {
    let lock_path = repository().join("Cargo.lock");
    let lockfile = fs::read_to_string(&lock_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", lock_path.display()));
    let commit =
        zed_icons_commit(&lockfile).expect("Zed's `icons` package commit must exist in Cargo.lock");
    let short = &commit[..7];
    let checkouts = cargo_home().join("git/checkouts");
    let mut zed_dirs: Vec<PathBuf> = fs::read_dir(&checkouts)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", checkouts.display()))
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
    for dir in zed_dirs {
        let candidate = dir.join(short).join("assets/icons/chevron_left.svg");
        if candidate.is_file() {
            return fs::read(&candidate)
                .unwrap_or_else(|err| panic!("failed to read {}: {err}", candidate.display()));
        }
    }
    panic!(
        "Zed chevron_left.svg not found in {} for commit {short}",
        checkouts.display()
    );
}

#[test]
fn chevron_left_icon_bytes_equal_zeds_chevron_left_at_the_pin() {
    assert_eq!(IconName::ChevronLeft.path(), "icons/chevron_left.svg");
    assert_eq!(
        IconId::from(IconName::ChevronLeft).as_str(),
        "yard.chevron_left"
    );

    let bundled = Assets
        .load(IconName::ChevronLeft.path())
        .expect("Assets::load must succeed")
        .expect("IconName::ChevronLeft must be bundled");
    let expected = zed_chevron_left_bytes();
    assert_eq!(
        bundled.as_ref(),
        expected.as_slice(),
        "IconName::ChevronLeft must bundle Zed's chevron_left.svg byte for byte at the pin, replacing Lucide's"
    );
}
