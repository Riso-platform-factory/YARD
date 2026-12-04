#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/rich_text.rs"]
mod support;

use gpui::{FontStyle, FontWeight, TestAppContext};
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use support::FontCaptureTextSystem;

const LILEX_TTFS: &[&str] = &[
    "Lilex-Regular.ttf",
    "Lilex-Italic.ttf",
    "Lilex-Bold.ttf",
    "Lilex-BoldItalic.ttf",
];
const LILEX_LICENSE: &str = "OFL.txt";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository root exists")
        .to_path_buf()
}

fn zed_commit(lockfile: &str) -> Option<&str> {
    const ZED_GIT_PREFIX: &str = "git+https://github.com/zed-industries/zed";

    fn check<'a>(name: Option<&str>, source: Option<&'a str>) -> Option<&'a str> {
        if name != Some("gpui") {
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
        .expect("could not determine Cargo home");
    home.join(".cargo")
}

fn zed_lilex_dir() -> PathBuf {
    let lock_path = repository().join("Cargo.lock");
    let lockfile = fs::read_to_string(&lock_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", lock_path.display()));
    let commit = zed_commit(&lockfile)
        .unwrap_or_else(|| panic!("Zed's `gpui` package not found in {}", lock_path.display()));
    let short = &commit[..7];
    let checkouts = cargo_home().join("git/checkouts");
    let entries = fs::read_dir(&checkouts).unwrap_or_else(|err| {
        panic!(
            "Zed checkout directory not found at {}: {err}",
            checkouts.display()
        )
    });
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

    for zed_dir in zed_dirs {
        let candidate = zed_dir.join(short).join("assets/fonts/lilex");
        if candidate.is_dir() {
            return candidate;
        }
    }
    panic!(
        "Zed Lilex font directory not found under {} for pin {short}",
        checkouts.display()
    );
}

#[test]
fn bundled_lilex_fonts_and_ofl_license_match_zed_at_the_pin_byte_for_byte() {
    let yard_lilex = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts/lilex");
    let zed_lilex = zed_lilex_dir();

    assert!(
        yard_lilex.is_dir(),
        "expected bundled Lilex directory at {}",
        yard_lilex.display()
    );

    for file in LILEX_TTFS
        .iter()
        .copied()
        .chain(std::iter::once(LILEX_LICENSE))
    {
        let yard_path = yard_lilex.join(file);
        let zed_path = zed_lilex.join(file);
        assert!(
            yard_path.is_file(),
            "missing bundled Lilex file {}",
            yard_path.display()
        );
        let yard_bytes = fs::read(&yard_path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", yard_path.display()));
        let zed_bytes = fs::read(&zed_path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", zed_path.display()));
        assert_eq!(
            yard_bytes, zed_bytes,
            "bundled {file} must equal Zed's assets/fonts/lilex/{file} byte for byte"
        );
    }

    let license_text =
        fs::read_to_string(yard_lilex.join(LILEX_LICENSE)).expect("OFL.txt must be valid UTF-8");
    assert!(
        license_text.contains("SIL OPEN FONT LICENSE"),
        "bundled OFL.txt must contain the SIL Open Font License text"
    );
}

#[gpui::test]
fn ui_init_loads_all_four_lilex_faces_and_exposes_code_and_buffer_font(cx: &mut TestAppContext) {
    let text_system = FontCaptureTextSystem::default();
    let app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(text_system.clone()),
    );

    app.update(yard_ui::init);

    let zed_lilex = zed_lilex_dir();
    let loaded = text_system.loaded_fonts.lock().unwrap();
    for file in LILEX_TTFS {
        let expected = fs::read(zed_lilex.join(file))
            .unwrap_or_else(|err| panic!("failed to read Zed {file}: {err}"));
        assert!(
            loaded.contains(&expected),
            "yard_ui::init must pass {file} to text_system().add_fonts(..)"
        );
    }

    app.read(|cx| {
        let code_font = yard_ui::code_font(cx);
        assert_eq!(code_font.family.as_ref(), "Lilex");
        assert_eq!(code_font.weight, FontWeight::NORMAL);
        assert_eq!(code_font.style, FontStyle::Normal);

        let buffer_font = theme::theme_settings(cx).buffer_font(cx);
        assert_eq!(
            buffer_font.family.as_ref(),
            "Lilex",
            "theme's buffer_font must resolve to Lilex"
        );
        assert_eq!(buffer_font, &code_font);

        assert_eq!(
            yard_ui::ui_font(cx).family.as_ref(),
            "IBM Plex Sans",
            "UI font must remain IBM Plex Sans"
        );
    });
}
