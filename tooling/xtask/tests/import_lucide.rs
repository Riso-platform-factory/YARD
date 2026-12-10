#![cfg(feature = "dev")]
//! Contract tests for `xtask/import_lucide` (#64 part A): converting a Lucide
//! `1.89.0` zip archive into normalized `16x16` SVGs, excluding deprecated
//! icons, aliases, Zed semantic duplicates, and Zed filename/keycap collisions,
//! producing deterministic bytes across runs, and refusing invalid archives or
//! unsafe SVGs with a typed [`xtask::ImportLucideError`] without writing files.
//!
//! Assumed seams in `xtask` (`tooling/xtask/src/dev/import_lucide.rs`,
//! re-exported at the `xtask` crate root under `#[cfg(feature = "dev")]`):
//! - `pub const LUCIDE_VERSION: &str = "1.89.0";`
//! - `pub fn import_lucide(archive: &Path, out_dir: &Path) -> Result<ImportedLucide, ImportLucideError>`
//! - `pub struct ImportedLucide { pub converted: usize, pub deprecated: usize, pub aliases: usize, pub zed_duplicates: usize, pub zed_collisions: usize }`
//! - `pub enum ImportLucideError`:
//!   - `Io(std::io::Error)`
//!   - `InvalidArchive(String)`
//!   - `WrongVersion { found: String }`
//!   - `MissingIconsDir`
//!   - `InvalidMetadata { icon: String, reason: String }`
//!   - `InvalidSvg { icon: String, reason: String }`
//!   - `ExternalResource { icon: String }`
//! - CLI subcommand: `cargo xtask import-lucide <ARCHIVE> [OUT_DIR]` (defaulting
//!   `OUT_DIR` to `<repo>/crates/yard_ui/assets/lucide` when omitted).

#[allow(dead_code)]
mod support;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};
use support::tempdir;
use xtask::{
    ImportLucideError, ImportedLucide, LUCIDE_VERSION, import_lucide, import_lucide_for_test,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// IEEE 802.3 CRC-32 for standard PKWARE stored (method 0) zip entries.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Writes a spec-compliant stored (compression method 0) `.zip` archive at
/// `dest` from `(entry_path, contents)` pairs.
fn write_zip(dest: &Path, entries: &[(&str, &[u8])]) {
    let entries: Vec<(&str, &[u8], Option<u32>)> = entries
        .iter()
        .map(|&(name, data)| (name, data, None))
        .collect();
    write_zip_with_modes(dest, &entries);
}

/// Writes a spec-compliant stored (compression method 0) `.zip` archive at
/// `dest` with optional Unix external file attributes (e.g. `0o120777 << 16`
/// for a symlink entry).
fn write_zip_with_modes(dest: &Path, entries: &[(&str, &[u8], Option<u32>)]) {
    debug_assert_eq!(crc32(b"123456789"), 0xCBF4_3926);

    // Valid MS-DOS date 1980-01-01 (year offset 0, month 1, day 1) and time 00:00:00.
    const DOS_TIME: u16 = 0x0000;
    const DOS_DATE: u16 = (1 << 5) | 1;
    const UTF8_FLAG: u16 = 0x0800;
    const VERSION_NEEDED: u16 = 20;
    const VERSION_MADE_BY_UNIX: u16 = (3 << 8) | 20;

    let mut out = Vec::new();
    let mut central = Vec::new();

    for &(name, data, mode) in entries {
        let local_offset = u32::try_from(out.len()).expect("fixture zip fits in 32-bit offset");
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).expect("entry name fits u16");
        let data_len = u32::try_from(data.len()).expect("entry data fits u32");
        let sum = crc32(data);

        // Local file header (`PK\x03\x04`).
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&VERSION_NEEDED.to_le_bytes());
        out.extend_from_slice(&UTF8_FLAG.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // Stored (method 0)
        out.extend_from_slice(&DOS_TIME.to_le_bytes());
        out.extend_from_slice(&DOS_DATE.to_le_bytes());
        out.extend_from_slice(&sum.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // Extra field length
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        let external_attrs = mode.unwrap_or_else(|| {
            if name.ends_with('/') {
                (0o040755u32 << 16) | 0x10
            } else {
                0o100644u32 << 16
            }
        });

        // Central directory file header (`PK\x01\x02`).
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&VERSION_MADE_BY_UNIX.to_le_bytes());
        central.extend_from_slice(&VERSION_NEEDED.to_le_bytes());
        central.extend_from_slice(&UTF8_FLAG.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // Stored (method 0)
        central.extend_from_slice(&DOS_TIME.to_le_bytes());
        central.extend_from_slice(&DOS_DATE.to_le_bytes());
        central.extend_from_slice(&sum.to_le_bytes());
        central.extend_from_slice(&data_len.to_le_bytes());
        central.extend_from_slice(&data_len.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // Extra field length
        central.extend_from_slice(&0u16.to_le_bytes()); // File comment length
        central.extend_from_slice(&0u16.to_le_bytes()); // Disk number start
        central.extend_from_slice(&0u16.to_le_bytes()); // Internal file attributes
        central.extend_from_slice(&external_attrs.to_le_bytes());
        central.extend_from_slice(&local_offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = u32::try_from(out.len()).expect("central directory offset fits u32");
    let cd_size = u32::try_from(central.len()).expect("central directory size fits u32");
    let count = u16::try_from(entries.len()).expect("entry count fits u16");
    out.extend_from_slice(&central);

    // End of central directory record (`PK\x05\x06`).
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // Disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // Start disk
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // Comment length

    fs::write(dest, out).unwrap();
}

fn lucide_svg(children: &str) -> String {
    format!(
        "<svg\n  xmlns=\"http://www.w3.org/2000/svg\"\n  width=\"24\"\n  height=\"24\"\n  viewBox=\"0 0 24 24\"\n  fill=\"none\"\n  stroke=\"currentColor\"\n  stroke-width=\"2\"\n  stroke-linecap=\"round\"\n  stroke-linejoin=\"round\"\n>\n{children}\n</svg>\n"
    )
}

const CALENDAR_CHILDREN: &str = "  <path d=\"M8 2v4\" />\n  <path d=\"M16 2v4\" />\n  <rect width=\"18\" height=\"18\" x=\"3\" y=\"4\" rx=\"2\" />\n  <path d=\"M3 10h18\" />";
const ARROW_DOWN_0_1_CHILDREN: &str = "  <path d=\"m3 16 4 4 4-4\" />\n  <path d=\"M7 20V4\" />\n  <rect x=\"15\" y=\"4\" width=\"4\" height=\"6\" ry=\"2\" />\n  <path d=\"M17 20v-6h-2\" />\n  <path d=\"M15 20h4\" />";
const BRAIN_CIRCUIT_CHILDREN: &str = "  <path d=\"M12 5a3 3 0 1 0-5.997.125 4 4 0 0 0-2.526 5.77 4 4 0 0 0 .556 6.588A4 4 0 1 0 12 18Z\" />\n  <path d=\"M9 13a4.5 4.5 0 0 0 3-4\" />\n  <circle cx=\"16\" cy=\"13\" r=\".5\" fill=\"currentColor\" />";

const STANDARD_JSON: &str = "{\n  \"$schema\": \"../icon.schema.json\",\n  \"contributors\": [\"colebemis\"],\n  \"tags\": [\"fixture\"],\n  \"categories\": [\"design\"]\n}\n";
const DEPRECATED_JSON: &str = "{\n  \"$schema\": \"../icon.schema.json\",\n  \"contributors\": [\"lucide\"],\n  \"tags\": [\"currency\"],\n  \"categories\": [\"finance\"],\n  \"deprecated\": true,\n  \"deprecationReason\": \"icon.use-case\"\n}\n";
const ALIASED_JSON: &str = "{\n  \"$schema\": \"../icon.schema.json\",\n  \"contributors\": [\"lucide\"],\n  \"tags\": [\"arrows\", \"numbers\"],\n  \"categories\": [\"arrows\"],\n  \"aliases\": [\n    {\n      \"name\": \"arrow-down-01\",\n      \"deprecationReason\": \"alias.name\",\n      \"deprecated\": true\n    }\n  ]\n}\n";

/// Builds the standard valid Lucide 1.89.0 fixture archive at `dest`:
/// - 3 canonical icons to convert (`calendar`, `arrow-down-0-1`, `brain-circuit`)
/// - 1 deprecated icon (`swiss-franc`)
/// - 1 alias SVG (`arrow-down-01.svg`, declared in `arrow-down-0-1.json`)
/// - 2 Zed semantic duplicates (`x`, `panel-left-open`)
/// - 2 Zed filename collisions (`check` from `IconName`, `delete` from Zed keycaps)
fn build_valid_fixture_zip(dest: &Path) {
    let calendar_svg = lucide_svg(CALENDAR_CHILDREN);
    let arrow_svg = lucide_svg(ARROW_DOWN_0_1_CHILDREN);
    let brain_svg = lucide_svg(BRAIN_CIRCUIT_CHILDREN);
    let simple_svg = lucide_svg("  <path d=\"M18 6 6 18\" />\n  <path d=\"m6 6 12 12\" />");

    write_zip(
        dest,
        &[
            ("lucide-1.89.0/", b""),
            ("lucide-1.89.0/icons/", b""),
            ("lucide-1.89.0/icons/calendar.svg", calendar_svg.as_bytes()),
            (
                "lucide-1.89.0/icons/calendar.json",
                STANDARD_JSON.as_bytes(),
            ),
            (
                "lucide-1.89.0/icons/arrow-down-0-1.svg",
                arrow_svg.as_bytes(),
            ),
            (
                "lucide-1.89.0/icons/arrow-down-0-1.json",
                ALIASED_JSON.as_bytes(),
            ),
            // Alias file matching `arrow-down-0-1.json`'s `aliases`: must be left out.
            (
                "lucide-1.89.0/icons/arrow-down-01.svg",
                arrow_svg.as_bytes(),
            ),
            (
                "lucide-1.89.0/icons/brain-circuit.svg",
                brain_svg.as_bytes(),
            ),
            (
                "lucide-1.89.0/icons/brain-circuit.json",
                STANDARD_JSON.as_bytes(),
            ),
            // Deprecated icon: must be left out.
            ("lucide-1.89.0/icons/swiss-franc.svg", simple_svg.as_bytes()),
            (
                "lucide-1.89.0/icons/swiss-franc.json",
                DEPRECATED_JSON.as_bytes(),
            ),
            // Zed semantic duplicates (`Close` -> `x`, `ThreadsSidebarLeftOpen` -> `panel-left-open`).
            ("lucide-1.89.0/icons/x.svg", simple_svg.as_bytes()),
            ("lucide-1.89.0/icons/x.json", STANDARD_JSON.as_bytes()),
            (
                "lucide-1.89.0/icons/panel-left-open.svg",
                simple_svg.as_bytes(),
            ),
            (
                "lucide-1.89.0/icons/panel-left-open.json",
                STANDARD_JSON.as_bytes(),
            ),
            // Zed exact-name collisions (`check.svg` IconName and `delete.svg` bundled keycap).
            ("lucide-1.89.0/icons/check.svg", simple_svg.as_bytes()),
            ("lucide-1.89.0/icons/check.json", STANDARD_JSON.as_bytes()),
            ("lucide-1.89.0/icons/delete.svg", simple_svg.as_bytes()),
            ("lucide-1.89.0/icons/delete.json", STANDARD_JSON.as_bytes()),
        ],
    );
}

fn read_dir_files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap_or_else(|err| panic!("read {}: {err}", dir.display())) {
        let entry = entry.unwrap();
        let path = entry.path();
        assert!(
            path.is_file(),
            "expected only flat files in {}, found {}",
            dir.display(),
            path.display()
        );
        let name = entry.file_name().to_string_lossy().into_owned();
        files.insert(name, fs::read(&path).unwrap());
    }
    files
}

/// Checks that `svg` is normalized to Zed's `16x16` grid with its inner shapes
/// wrapped in `<g transform="translate(.8 .8) scale(.6)">...</g>` and every
/// expected snippet (`d="..."`, child attributes) preserved verbatim.
fn assert_normalized_svg(file_name: &str, bytes: &[u8], expected_verbatim_snippets: &[&str]) {
    let text = std::str::from_utf8(bytes)
        .unwrap_or_else(|err| panic!("{file_name}: output SVG must be UTF-8: {err}"));
    assert!(
        !text.contains("\r\n"),
        "{file_name}: output SVG must use LF, not CRLF"
    );
    assert!(
        !text.contains("<!--") && !text.contains("class="),
        "{file_name}: output SVG must not carry lucide-static comments or classes:\n{text}"
    );

    let trimmed = text.trim();
    let (open_svg, rest) = trimmed
        .strip_prefix("<svg")
        .and_then(|after_svg| after_svg.split_once('>'))
        .unwrap_or_else(|| panic!("{file_name}: expected root `<svg ...>`:\n{text}"));

    for attr in [
        "xmlns=\"http://www.w3.org/2000/svg\"",
        "width=\"16\"",
        "height=\"16\"",
        "viewBox=\"0 0 16 16\"",
        "fill=\"none\"",
        "stroke=\"currentColor\"",
        "stroke-width=\"2\"",
        "stroke-linecap=\"round\"",
        "stroke-linejoin=\"round\"",
    ] {
        assert!(
            open_svg.contains(attr),
            "{file_name}: root `<svg>` missing `{attr}` in `<svg{open_svg}>`"
        );
    }
    assert!(
        !open_svg.contains("24"),
        "{file_name}: root `<svg>` still references 24x24 grid: `<svg{open_svg}>`"
    );

    let inner = rest
        .strip_suffix("</svg>")
        .unwrap_or_else(|| panic!("{file_name}: expected closing `</svg>`:\n{text}"))
        .trim();
    let group_body = inner
        .strip_prefix("<g transform=\"translate(.8 .8) scale(.6)\">")
        .and_then(|after_g| after_g.strip_suffix("</g>"))
        .unwrap_or_else(|| {
            panic!(
                "{file_name}: expected children wrapped in `<g transform=\"translate(.8 .8) scale(.6)\">...</g>`, got:\n{inner}"
            )
        });

    for snippet in expected_verbatim_snippets {
        assert!(
            group_body.contains(snippet),
            "{file_name}: expected verbatim child data `{snippet}` inside `<g>`, got:\n{group_body}"
        );
    }
}

#[test]
fn pinned_lucide_version_constant_is_1_89_0() {
    assert_eq!(LUCIDE_VERSION, "1.89.0");
}

#[test]
fn fixture_archive_converts_expected_icons_and_skips_deprecated_aliases_and_zed_overlaps() {
    let temp = tempdir();
    let archive = temp.path().join("lucide-1.89.0.zip");
    let out_dir = temp.path().join("lucide-out");
    build_valid_fixture_zip(&archive);

    let report = import_lucide(&archive, &out_dir).expect("valid fixture archive imports");
    assert_eq!(
        report,
        ImportedLucide {
            converted: 3,
            deprecated: 1,
            aliases: 1,
            zed_duplicates: 2,
            zed_collisions: 2,
        }
    );

    let files = read_dir_files(&out_dir);
    let names: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        ["arrow_down_0_1.svg", "brain_circuit.svg", "calendar.svg"],
        "only non-deprecated, non-alias, non-Zed-colliding icons should be written, in snake_case"
    );

    assert_normalized_svg(
        "calendar.svg",
        &files["calendar.svg"],
        &[
            "d=\"M8 2v4\"",
            "d=\"M16 2v4\"",
            "width=\"18\"",
            "height=\"18\"",
            "x=\"3\"",
            "y=\"4\"",
            "rx=\"2\"",
            "d=\"M3 10h18\"",
        ],
    );
    assert_normalized_svg(
        "arrow_down_0_1.svg",
        &files["arrow_down_0_1.svg"],
        &[
            "d=\"m3 16 4 4 4-4\"",
            "d=\"M7 20V4\"",
            "ry=\"2\"",
            "d=\"M17 20v-6h-2\"",
            "d=\"M15 20h4\"",
        ],
    );
    assert_normalized_svg(
        "brain_circuit.svg",
        &files["brain_circuit.svg"],
        &[
            "d=\"M12 5a3 3 0 1 0-5.997.125 4 4 0 0 0-2.526 5.77 4 4 0 0 0 .556 6.588A4 4 0 1 0 12 18Z\"",
            "d=\"M9 13a4.5 4.5 0 0 0 3-4\"",
            "cx=\"16\"",
            "cy=\"13\"",
            "r=\".5\"",
            "fill=\"currentColor\"",
        ],
    );
}

#[test]
fn running_twice_gives_identical_bytes_preserves_notice_and_matches_cli() {
    let temp = tempdir();
    let archive = temp.path().join("lucide-1.89.0.zip");
    let lib_out = temp.path().join("lib-out");
    let cli_out = temp.path().join("cli-out");
    build_valid_fixture_zip(&archive);

    import_lucide(&archive, &lib_out).expect("first import succeeds");
    let first_pass = read_dir_files(&lib_out);

    // A second run must remove stale `.svg` files, keep `NOTICE` intact, and
    // produce byte-for-byte identical `.svg` files.
    let notice_bytes = b"Lucide notice sentinel\n";
    fs::write(lib_out.join("NOTICE"), notice_bytes).unwrap();
    fs::write(lib_out.join("stale_leftover.svg"), b"<svg/>").unwrap();

    import_lucide(&archive, &lib_out).expect("second import succeeds");
    let mut second_pass = read_dir_files(&lib_out);
    assert_eq!(
        second_pass.remove("NOTICE").as_deref(),
        Some(&notice_bytes[..]),
        "re-importing into assets/lucide must not delete NOTICE"
    );
    assert_eq!(
        second_pass, first_pass,
        "running import_lucide twice must produce identical SVG files and bytes"
    );

    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(xtask::repository())
        .args([
            "import-lucide",
            archive.to_str().unwrap(),
            cli_out.to_str().unwrap(),
        ])
        .output()
        .expect("xtask binary runs");
    assert!(
        output.status.success(),
        "expected `cargo xtask import-lucide <archive> <out-dir>` to succeed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let cli_files = read_dir_files(&cli_out);
    assert_eq!(
        cli_files, first_pass,
        "CLI `import-lucide` output must match `xtask::import_lucide` byte for byte"
    );
}

#[test]
fn refuses_wrong_version_with_typed_error_and_writes_nothing() {
    let temp = tempdir();
    let archive = temp.path().join("lucide-1.88.0.zip");
    let out_dir = temp.path().join("wrong-version-out");
    let svg = lucide_svg(CALENDAR_CHILDREN);
    write_zip(
        &archive,
        &[
            ("lucide-1.88.0/icons/calendar.svg", svg.as_bytes()),
            (
                "lucide-1.88.0/icons/calendar.json",
                STANDARD_JSON.as_bytes(),
            ),
        ],
    );

    let err = import_lucide(&archive, &out_dir).expect_err("wrong Lucide version must fail");
    assert!(
        matches!(err, ImportLucideError::WrongVersion { ref found } if found.contains("1.88.0")),
        "expected ImportLucideError::WrongVersion naming 1.88.0, got: {err:?}"
    );
    assert!(
        !out_dir.exists(),
        "refused import must write nothing to out_dir"
    );

    let cli_out = temp.path().join("cli-wrong-version-out");
    let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(xtask::repository())
        .args([
            "import-lucide",
            archive.to_str().unwrap(),
            cli_out.to_str().unwrap(),
        ])
        .output()
        .expect("xtask binary runs");
    assert!(
        !output.status.success(),
        "CLI must exit non-zero on wrong version"
    );
    assert!(
        !cli_out.exists(),
        "CLI must write nothing on wrong version refusal"
    );
}

#[test]
fn refuses_missing_icons_folder_or_missing_icon_metadata_and_writes_nothing() {
    let temp = tempdir();

    let no_icons_zip = temp.path().join("no-icons.zip");
    let no_icons_out = temp.path().join("no-icons-out");
    write_zip(&no_icons_zip, &[("lucide-1.89.0/README.md", b"# Lucide\n")]);
    let err = import_lucide(&no_icons_zip, &no_icons_out)
        .expect_err("archive without icons/ folder must be refused");
    assert!(
        matches!(err, ImportLucideError::MissingIconsDir),
        "expected ImportLucideError::MissingIconsDir, got: {err:?}"
    );
    assert!(!no_icons_out.exists());

    let missing_json_zip = temp.path().join("missing-json.zip");
    let missing_json_out = temp.path().join("missing-json-out");
    let svg = lucide_svg(CALENDAR_CHILDREN);
    write_zip(
        &missing_json_zip,
        &[("lucide-1.89.0/icons/calendar.svg", svg.as_bytes())],
    );
    let err = import_lucide(&missing_json_zip, &missing_json_out)
        .expect_err("non-alias SVG without matching .json must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidMetadata { ref icon, .. } if icon == "calendar"),
        "expected ImportLucideError::InvalidMetadata for `calendar`, got: {err:?}"
    );
    assert!(!missing_json_out.exists());
}

#[test]
fn refuses_malformed_svg_and_leaves_output_untouched() {
    let temp = tempdir();
    let good_svg = lucide_svg(CALENDAR_CHILDREN);

    // Case 1: unclosed XML element, even alongside a valid icon earlier in the archive.
    let broken_xml_zip = temp.path().join("broken-xml.zip");
    let broken_xml_out = temp.path().join("broken-xml-out");
    write_zip(
        &broken_xml_zip,
        &[
            ("lucide-1.89.0/icons/a-valid.svg", good_svg.as_bytes()),
            ("lucide-1.89.0/icons/a-valid.json", STANDARD_JSON.as_bytes()),
            (
                "lucide-1.89.0/icons/z-broken.svg",
                b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\"><path d=\"M1 2\"",
            ),
            (
                "lucide-1.89.0/icons/z-broken.json",
                STANDARD_JSON.as_bytes(),
            ),
        ],
    );
    let err = import_lucide(&broken_xml_zip, &broken_xml_out)
        .expect_err("malformed XML SVG must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidSvg { ref icon, .. } if icon == "z-broken"),
        "expected ImportLucideError::InvalidSvg for `z-broken`, got: {err:?}"
    );
    assert!(
        !broken_xml_out.exists(),
        "even when an earlier icon in the archive is valid, a malformed SVG must write nothing"
    );

    // Case 2: unexpected viewBox / dimensions on an existing directory preserves prior contents.
    let wrong_grid_zip = temp.path().join("wrong-grid.zip");
    let existing_out = temp.path().join("existing-out");
    fs::create_dir_all(&existing_out).unwrap();
    fs::write(existing_out.join("NOTICE"), b"keep me").unwrap();
    write_zip(
        &wrong_grid_zip,
        &[
            (
                "lucide-1.89.0/icons/wrong-grid.svg",
                b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"32\" height=\"32\" viewBox=\"0 0 32 32\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M2 2h28\"/></svg>",
            ),
            (
                "lucide-1.89.0/icons/wrong-grid.json",
                STANDARD_JSON.as_bytes(),
            ),
        ],
    );
    let err = import_lucide(&wrong_grid_zip, &existing_out)
        .expect_err("non-24x24 source SVG must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidSvg { ref icon, .. } if icon == "wrong-grid"),
        "expected ImportLucideError::InvalidSvg for `wrong-grid`, got: {err:?}"
    );
    assert_eq!(
        read_dir_files(&existing_out),
        BTreeMap::from([("NOTICE".to_owned(), b"keep me".to_vec())]),
        "refused import must not write partial SVGs or alter existing files"
    );
}

#[test]
fn refuses_svg_with_image_feimage_or_external_href_and_writes_nothing() {
    let temp = tempdir();
    let good_svg = lucide_svg(CALENDAR_CHILDREN);

    let cases: &[(&str, &str)] = &[
        (
            "embedded-image",
            "  <image width=\"12\" height=\"12\" href=\"#local\" />",
        ),
        (
            "filter-image",
            "  <defs><filter id=\"f\"><feImage href=\"#local\" /></filter></defs><path d=\"M2 2h20\" />",
        ),
        (
            "external-href",
            "  <use href=\"https://example.com/sprite.svg#icon\" />",
        ),
        (
            "external-xlink",
            "  <a xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink:href=\"file:///etc/passwd\"><path d=\"M2 2h20\" /></a>",
        ),
    ];

    for &(bad_name, bad_child) in cases {
        let archive = temp.path().join(format!("{bad_name}.zip"));
        let out_dir = temp.path().join(format!("{bad_name}-out"));
        let bad_svg = lucide_svg(bad_child);
        let svg_entry = format!("lucide-1.89.0/icons/{bad_name}.svg");
        let json_entry = format!("lucide-1.89.0/icons/{bad_name}.json");

        write_zip(
            &archive,
            &[
                ("lucide-1.89.0/icons/a-calendar.svg", good_svg.as_bytes()),
                (
                    "lucide-1.89.0/icons/a-calendar.json",
                    STANDARD_JSON.as_bytes(),
                ),
                (&svg_entry, bad_svg.as_bytes()),
                (&json_entry, STANDARD_JSON.as_bytes()),
            ],
        );

        let err = import_lucide(&archive, &out_dir).unwrap_err();
        assert!(
            matches!(err, ImportLucideError::ExternalResource { ref icon } if icon == bad_name),
            "expected ImportLucideError::ExternalResource for `{bad_name}`, got: {err:?}"
        );
        assert!(
            !out_dir.exists(),
            "external-resource refusal for `{bad_name}` must write nothing"
        );
    }
}

#[test]
fn release_archive_layout_imports_and_refuses_bad_version_name_or_mixed_roots() {
    let temp = tempdir();
    let calendar_svg = lucide_svg(CALENDAR_CHILDREN);
    let arrow_svg = lucide_svg(ARROW_DOWN_0_1_CHILDREN);

    // 1. Valid release archive (`icons/` at root, version in `lucide-icons-1.89.0.zip`).
    let valid_zip = temp
        .path()
        .join(format!("lucide-icons-{LUCIDE_VERSION}.zip"));
    let valid_out = temp.path().join("release-valid-out");
    write_zip(
        &valid_zip,
        &[
            ("icons/", b""),
            ("icons/calendar.svg", calendar_svg.as_bytes()),
            ("icons/calendar.json", STANDARD_JSON.as_bytes()),
            ("icons/arrow-down-0-1.svg", arrow_svg.as_bytes()),
            ("icons/arrow-down-0-1.json", ALIASED_JSON.as_bytes()),
            ("icons/arrow-down-01.svg", arrow_svg.as_bytes()),
        ],
    );
    let report = import_lucide(&valid_zip, &valid_out).expect("valid release archive imports");
    assert_eq!(
        report,
        ImportedLucide {
            converted: 2,
            aliases: 1,
            ..ImportedLucide::default()
        }
    );
    let files = read_dir_files(&valid_out);
    assert_eq!(
        files.keys().map(String::as_str).collect::<Vec<_>>(),
        ["arrow_down_0_1.svg", "calendar.svg"]
    );
    assert_normalized_svg(
        "calendar.svg",
        &files["calendar.svg"],
        &["d=\"M8 2v4\"", "d=\"M3 10h18\""],
    );

    // 2. Wrong version in release filename.
    let wrong_ver_zip = temp.path().join("lucide-icons-1.88.0.zip");
    let wrong_ver_out = temp.path().join("release-wrong-ver-out");
    write_zip(
        &wrong_ver_zip,
        &[
            ("icons/calendar.svg", calendar_svg.as_bytes()),
            ("icons/calendar.json", STANDARD_JSON.as_bytes()),
        ],
    );
    let err = import_lucide(&wrong_ver_zip, &wrong_ver_out)
        .expect_err("wrong version in release filename must be refused");
    assert!(
        matches!(err, ImportLucideError::WrongVersion { ref found } if found == "1.88.0"),
        "expected WrongVersion(1.88.0), got: {err:?}"
    );
    assert!(!wrong_ver_out.exists());

    // 3. Archive filename without a version.
    for bad_name in ["lucide-icons.zip", "release.zip"] {
        let no_ver_zip = temp.path().join(bad_name);
        let no_ver_out = temp.path().join(format!("{bad_name}-out"));
        write_zip(
            &no_ver_zip,
            &[
                ("icons/calendar.svg", calendar_svg.as_bytes()),
                ("icons/calendar.json", STANDARD_JSON.as_bytes()),
            ],
        );
        let err = import_lucide(&no_ver_zip, &no_ver_out)
            .expect_err("release archive without version in filename must be refused");
        assert!(
            matches!(err, ImportLucideError::InvalidArchive(_)),
            "expected InvalidArchive for `{bad_name}`, got: {err:?}"
        );
        assert!(!no_ver_out.exists());
    }

    // 4. Mixed roots (`icons/` and `lucide-1.89.0/icons/` in the same zip), in both orders.
    let mixed_dir_a = temp.path().join("mixed-a");
    let mixed_dir_b = temp.path().join("mixed-b");
    fs::create_dir_all(&mixed_dir_a).unwrap();
    fs::create_dir_all(&mixed_dir_b).unwrap();

    let mixed_zip_a = mixed_dir_a.join(format!("lucide-icons-{LUCIDE_VERSION}.zip"));
    let mixed_out_a = temp.path().join("mixed-a-out");
    write_zip(
        &mixed_zip_a,
        &[
            ("icons/calendar.svg", calendar_svg.as_bytes()),
            ("icons/calendar.json", STANDARD_JSON.as_bytes()),
            ("lucide-1.89.0/icons/bell.svg", arrow_svg.as_bytes()),
            ("lucide-1.89.0/icons/bell.json", STANDARD_JSON.as_bytes()),
        ],
    );
    let err = import_lucide(&mixed_zip_a, &mixed_out_a).expect_err("mixed roots must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for mixed roots (release first), got: {err:?}"
    );
    assert!(!mixed_out_a.exists());

    let mixed_zip_b = mixed_dir_b.join(format!("lucide-icons-{LUCIDE_VERSION}.zip"));
    let mixed_out_b = temp.path().join("mixed-b-out");
    write_zip(
        &mixed_zip_b,
        &[
            ("lucide-1.89.0/icons/bell.svg", arrow_svg.as_bytes()),
            ("lucide-1.89.0/icons/bell.json", STANDARD_JSON.as_bytes()),
            ("icons/calendar.svg", calendar_svg.as_bytes()),
            ("icons/calendar.json", STANDARD_JSON.as_bytes()),
        ],
    );
    let err = import_lucide(&mixed_zip_b, &mixed_out_b).expect_err("mixed roots must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for mixed roots (snapshot first), got: {err:?}"
    );
    assert!(!mixed_out_b.exists());
}

#[test]
fn refuses_zip_safety_violations_and_writes_nothing() {
    let temp = tempdir();
    let good_svg = lucide_svg(CALENDAR_CHILDREN);

    // 1. Path traversal (`icons/../evil.svg`).
    let traversal_dir = temp.path().join("traversal");
    fs::create_dir_all(&traversal_dir).unwrap();
    let traversal_zip = traversal_dir.join(format!("lucide-icons-{LUCIDE_VERSION}.zip"));
    let traversal_out = temp.path().join("traversal-out");
    write_zip(
        &traversal_zip,
        &[
            ("icons/calendar.svg", good_svg.as_bytes()),
            ("icons/calendar.json", STANDARD_JSON.as_bytes()),
            ("icons/../evil.svg", good_svg.as_bytes()),
        ],
    );
    let err = import_lucide(&traversal_zip, &traversal_out)
        .expect_err("path traversal entry must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for path traversal, got: {err:?}"
    );
    assert!(!traversal_out.exists());

    // 1b. File outside `icons/` alongside valid icons.
    let outside_dir = temp.path().join("outside-icons");
    fs::create_dir_all(&outside_dir).unwrap();
    let outside_zip = outside_dir.join(format!("lucide-icons-{LUCIDE_VERSION}.zip"));
    let outside_out = temp.path().join("outside-icons-out");
    write_zip(
        &outside_zip,
        &[
            ("icons/calendar.svg", good_svg.as_bytes()),
            ("icons/calendar.json", STANDARD_JSON.as_bytes()),
            ("evil.svg", good_svg.as_bytes()),
        ],
    );
    let err =
        import_lucide(&outside_zip, &outside_out).expect_err("file outside icons/ must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for file outside icons/, got: {err:?}"
    );
    assert!(!outside_out.exists());

    // 2. Nested folder (`icons/sub/a.svg`).
    let nested_dir = temp.path().join("nested");
    fs::create_dir_all(&nested_dir).unwrap();
    let nested_zip = nested_dir.join(format!("lucide-icons-{LUCIDE_VERSION}.zip"));
    let nested_out = temp.path().join("nested-out");
    write_zip(
        &nested_zip,
        &[
            ("icons/calendar.svg", good_svg.as_bytes()),
            ("icons/calendar.json", STANDARD_JSON.as_bytes()),
            ("icons/sub/a.svg", good_svg.as_bytes()),
            ("icons/sub/a.json", STANDARD_JSON.as_bytes()),
        ],
    );
    let err =
        import_lucide(&nested_zip, &nested_out).expect_err("nested folder entry must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for nested folder, got: {err:?}"
    );
    assert!(!nested_out.exists());

    // 3. Symlink entry (valid SVG payload so only the symlink mode can reject it).
    let symlink_zip = temp.path().join("symlink.zip");
    let symlink_out = temp.path().join("symlink-out");
    write_zip_with_modes(
        &symlink_zip,
        &[
            (
                "lucide-1.89.0/icons/calendar.svg",
                good_svg.as_bytes(),
                Some(0o120777u32 << 16),
            ),
            (
                "lucide-1.89.0/icons/calendar.json",
                STANDARD_JSON.as_bytes(),
                None,
            ),
        ],
    );
    let err = import_lucide(&symlink_zip, &symlink_out).expect_err("symlink entry must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for symlink entry, got: {err:?}"
    );
    assert!(!symlink_out.exists());

    // 4. Duplicate entry names.
    let dup_zip = temp.path().join("duplicate.zip");
    let dup_out = temp.path().join("duplicate-out");
    write_zip(
        &dup_zip,
        &[
            ("lucide-1.89.0/icons/calendar.svg", good_svg.as_bytes()),
            ("lucide-1.89.0/icons/calendar.svg", good_svg.as_bytes()),
            (
                "lucide-1.89.0/icons/calendar.json",
                STANDARD_JSON.as_bytes(),
            ),
        ],
    );
    let err = import_lucide(&dup_zip, &dup_out).expect_err("duplicate entries must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for duplicate entry names, got: {err:?}"
    );
    assert!(!dup_out.exists());

    // 5. Oversized SVG (> 16 KiB).
    let mut big_svg = good_svg.clone();
    big_svg.push_str(&" ".repeat(16 * 1024 + 1 - big_svg.len()));
    assert_eq!(big_svg.len(), 16 * 1024 + 1);
    let big_svg_zip = temp.path().join("oversized-svg.zip");
    let big_svg_out = temp.path().join("oversized-svg-out");
    write_zip(
        &big_svg_zip,
        &[
            ("lucide-1.89.0/icons/calendar.svg", big_svg.as_bytes()),
            (
                "lucide-1.89.0/icons/calendar.json",
                STANDARD_JSON.as_bytes(),
            ),
        ],
    );
    let err = import_lucide(&big_svg_zip, &big_svg_out).expect_err("oversized SVG must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for oversized SVG, got: {err:?}"
    );
    assert!(!big_svg_out.exists());

    // 6. Oversized JSON (> 64 KiB).
    let mut big_json = STANDARD_JSON.to_owned();
    big_json.push_str(&" ".repeat(64 * 1024 + 1 - big_json.len()));
    assert_eq!(big_json.len(), 64 * 1024 + 1);
    let big_json_zip = temp.path().join("oversized-json.zip");
    let big_json_out = temp.path().join("oversized-json-out");
    write_zip(
        &big_json_zip,
        &[
            ("lucide-1.89.0/icons/calendar.svg", good_svg.as_bytes()),
            ("lucide-1.89.0/icons/calendar.json", big_json.as_bytes()),
        ],
    );
    let err =
        import_lucide(&big_json_zip, &big_json_out).expect_err("oversized JSON must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for oversized JSON, got: {err:?}"
    );
    assert!(!big_json_out.exists());

    // 7. Non-SVG/JSON file in `icons/`.
    let non_svg_zip = temp.path().join("non-svg.zip");
    let non_svg_out = temp.path().join("non-svg-out");
    write_zip(
        &non_svg_zip,
        &[
            ("lucide-1.89.0/icons/calendar.svg", good_svg.as_bytes()),
            (
                "lucide-1.89.0/icons/calendar.json",
                STANDARD_JSON.as_bytes(),
            ),
            ("lucide-1.89.0/icons/notes.txt", b"not an icon\n"),
        ],
    );
    let err =
        import_lucide(&non_svg_zip, &non_svg_out).expect_err("non-SVG file in icons/ must fail");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for non-SVG file in icons/, got: {err:?}"
    );
    assert!(!non_svg_out.exists());

    // 8. Corrupt archive (not a zip file at all, and a zip with a corrupted CRC/payload byte).
    let garbage_zip = temp.path().join("corrupt-garbage.zip");
    let garbage_out = temp.path().join("corrupt-garbage-out");
    fs::write(&garbage_zip, b"not a zip archive at all").unwrap();
    let err = import_lucide(&garbage_zip, &garbage_out).expect_err("garbage zip must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for garbage zip, got: {err:?}"
    );
    assert!(!garbage_out.exists());

    let bad_crc_zip = temp.path().join("corrupt-crc.zip");
    let bad_crc_out = temp.path().join("corrupt-crc-out");
    write_zip(
        &bad_crc_zip,
        &[
            ("lucide-1.89.0/icons/calendar.svg", good_svg.as_bytes()),
            (
                "lucide-1.89.0/icons/calendar.json",
                STANDARD_JSON.as_bytes(),
            ),
        ],
    );
    let mut raw_zip = fs::read(&bad_crc_zip).unwrap();
    let needle = b"M8 2v4";
    let offset = raw_zip
        .windows(needle.len())
        .position(|window| window == needle)
        .expect("stored SVG payload appears verbatim in fixture zip");
    raw_zip[offset] ^= 0xFF;
    fs::write(&bad_crc_zip, raw_zip).unwrap();
    let err = import_lucide(&bad_crc_zip, &bad_crc_out).expect_err("corrupted CRC zip must fail");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for corrupted CRC zip, got: {err:?}"
    );
    assert!(!bad_crc_out.exists());

    // 9. Malformed JSON.
    let bad_json_zip = temp.path().join("malformed-json.zip");
    let bad_json_out = temp.path().join("malformed-json-out");
    write_zip(
        &bad_json_zip,
        &[
            ("lucide-1.89.0/icons/calendar.svg", good_svg.as_bytes()),
            ("lucide-1.89.0/icons/calendar.json", b"{not valid json"),
        ],
    );
    let err =
        import_lucide(&bad_json_zip, &bad_json_out).expect_err("malformed JSON must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidMetadata { ref icon, .. } if icon == "calendar"),
        "expected InvalidMetadata for `calendar`, got: {err:?}"
    );
    assert!(!bad_json_out.exists());

    // 10. Orphan JSON (no matching `.svg`).
    let orphan_zip = temp.path().join("orphan-json.zip");
    let orphan_out = temp.path().join("orphan-json-out");
    write_zip(
        &orphan_zip,
        &[
            ("lucide-1.89.0/icons/calendar.svg", good_svg.as_bytes()),
            (
                "lucide-1.89.0/icons/calendar.json",
                STANDARD_JSON.as_bytes(),
            ),
            ("lucide-1.89.0/icons/orphan.json", STANDARD_JSON.as_bytes()),
        ],
    );
    let err = import_lucide(&orphan_zip, &orphan_out).expect_err("orphan JSON must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidMetadata { ref icon, .. } if icon == "orphan"),
        "expected InvalidMetadata for `orphan`, got: {err:?}"
    );
    assert!(!orphan_out.exists());
}

#[test]
fn refuses_archive_with_too_many_entries_or_too_many_inflated_bytes() {
    let temp = tempdir();
    let minimal_svg = lucide_svg("  <path d=\"M2 2h20\" />");

    // 1. Too many entries (> 16,384) while staying well under the 32 MiB inflated budget.
    let too_many_zip = temp.path().join("too-many-entries.zip");
    let too_many_out = temp.path().join("too-many-entries-out");
    let names: Vec<String> = (0..8_193)
        .flat_map(|i| {
            [
                format!("lucide-1.89.0/icons/i{i}.svg"),
                format!("lucide-1.89.0/icons/i{i}.json"),
            ]
        })
        .collect();
    let entries: Vec<(&str, &[u8])> = names
        .iter()
        .map(|name| {
            if name.ends_with(".svg") {
                (name.as_str(), minimal_svg.as_bytes())
            } else {
                (name.as_str(), b"{}" as &[u8])
            }
        })
        .collect();
    assert!(entries.len() > 16_384);
    write_zip(&too_many_zip, &entries);
    let err = import_lucide(&too_many_zip, &too_many_out)
        .expect_err("archive exceeding entry cap must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for too many entries, got: {err:?}"
    );
    assert!(!too_many_out.exists());

    // 2. Too many inflated bytes (> 32 MiB) across entries well below both per-file and entry caps.
    let bomb_zip = temp.path().join("too-many-bytes.zip");
    let bomb_out = temp.path().join("too-many-bytes-out");
    let mut padded_json = String::from("{\"tags\":[]}");
    padded_json.push_str(&" ".repeat(64 * 1024 - padded_json.len()));
    assert_eq!(padded_json.len(), 64 * 1024);

    let file = File::create(&bomb_zip).unwrap();
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for i in 0..513 {
        writer
            .start_file(format!("lucide-1.89.0/icons/b{i}.svg"), options)
            .unwrap();
        writer.write_all(minimal_svg.as_bytes()).unwrap();
        writer
            .start_file(format!("lucide-1.89.0/icons/b{i}.json"), options)
            .unwrap();
        writer.write_all(padded_json.as_bytes()).unwrap();
    }
    writer.finish().unwrap();

    let err = import_lucide(&bomb_zip, &bomb_out)
        .expect_err("archive exceeding total inflated byte cap must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected InvalidArchive for too many inflated bytes, got: {err:?}"
    );
    assert!(!bomb_out.exists());
}

#[test]
fn refuses_non_standard_root_empty_svg_post_conversion_oversize_and_bad_stems() {
    let temp = tempdir();
    let good_svg = lucide_svg(CALENDAR_CHILDREN);

    // 1. Extra or differing root `<svg>` attributes.
    let bad_roots: &[(&str, &str)] = &[
        (
            "stroke-width",
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M2 2h20\" /></svg>\n",
        ),
        (
            "root-transform",
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" transform=\"rotate(90)\"><path d=\"M2 2h20\" /></svg>\n",
        ),
        (
            "root-fill",
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"currentColor\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M2 2h20\" /></svg>\n",
        ),
    ];
    for &(name, bad_svg) in bad_roots {
        let zip_path = temp.path().join(format!("{name}.zip"));
        let out_dir = temp.path().join(format!("{name}-out"));
        let svg_entry = format!("lucide-1.89.0/icons/{name}.svg");
        let json_entry = format!("lucide-1.89.0/icons/{name}.json");
        write_zip(
            &zip_path,
            &[
                ("lucide-1.89.0/icons/calendar.svg", good_svg.as_bytes()),
                (
                    "lucide-1.89.0/icons/calendar.json",
                    STANDARD_JSON.as_bytes(),
                ),
                (&svg_entry, bad_svg.as_bytes()),
                (&json_entry, STANDARD_JSON.as_bytes()),
            ],
        );
        let err = import_lucide(&zip_path, &out_dir)
            .expect_err("non-standard root attribute must be refused");
        assert!(
            matches!(err, ImportLucideError::InvalidSvg { ref icon, .. } if icon == name),
            "expected InvalidSvg for `{name}`, got: {err:?}"
        );
        assert!(!out_dir.exists());
    }

    // 2. SVGs that draw nothing (empty and comment-only).
    for (name, children) in [("empty-svg", ""), ("comment-only", "  <!-- nothing -->")] {
        let zip_path = temp.path().join(format!("{name}.zip"));
        let out_dir = temp.path().join(format!("{name}-out"));
        let empty_svg = lucide_svg(children);
        let svg_entry = format!("lucide-1.89.0/icons/{name}.svg");
        let json_entry = format!("lucide-1.89.0/icons/{name}.json");
        write_zip(
            &zip_path,
            &[
                (&svg_entry, empty_svg.as_bytes()),
                (&json_entry, STANDARD_JSON.as_bytes()),
            ],
        );
        let err =
            import_lucide(&zip_path, &out_dir).expect_err("SVG drawing nothing must be refused");
        assert!(
            matches!(err, ImportLucideError::InvalidSvg { ref icon, .. } if icon == name),
            "expected InvalidSvg for `{name}`, got: {err:?}"
        );
        assert!(!out_dir.exists());
    }

    // 3. Raw SVG <= 16 KiB that grows past 16 KiB once wrapped in the normalized `<g>` root.
    let prefix = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M0 0";
    let suffix = "\"/></svg>";
    let repeat_count = (16 * 1024 - prefix.len() - suffix.len() - 4) / 2;
    let grows_svg = format!("{prefix}{}{suffix}", "h1".repeat(repeat_count));
    assert!(
        grows_svg.len() <= 16 * 1024,
        "input must pass the 16 KiB read limit so normalization rejects the grown output"
    );
    let grows_zip = temp.path().join("grows-past-limit.zip");
    let grows_out = temp.path().join("grows-past-limit-out");
    write_zip(
        &grows_zip,
        &[
            ("lucide-1.89.0/icons/grows.svg", grows_svg.as_bytes()),
            ("lucide-1.89.0/icons/grows.json", STANDARD_JSON.as_bytes()),
        ],
    );
    let err = import_lucide(&grows_zip, &grows_out)
        .expect_err("SVG growing past 16 KiB on conversion must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidSvg { ref icon, .. } if icon == "grows"),
        "expected InvalidSvg for `grows`, got: {err:?}"
    );
    assert!(!grows_out.exists());

    // 4. Invalid kebab-case stems (`a--b`, `a-`).
    for bad_stem in ["a--b", "a-"] {
        let zip_path = temp.path().join(format!("stem-{bad_stem}.zip"));
        let out_dir = temp.path().join(format!("stem-{bad_stem}-out"));
        let svg_entry = format!("lucide-1.89.0/icons/{bad_stem}.svg");
        let json_entry = format!("lucide-1.89.0/icons/{bad_stem}.json");
        write_zip(
            &zip_path,
            &[
                (&svg_entry, good_svg.as_bytes()),
                (&json_entry, STANDARD_JSON.as_bytes()),
            ],
        );
        let err = import_lucide(&zip_path, &out_dir).expect_err("bad stem must be refused");
        assert!(
            matches!(err, ImportLucideError::InvalidArchive(_)),
            "expected InvalidArchive for stem `{bad_stem}`, got: {err:?}"
        );
        assert!(!out_dir.exists());
    }
}

#[test]
fn identical_drawings_share_canonical_bytes_with_single_trailing_lf() {
    let temp = tempdir();
    let archive = temp.path().join("identical.zip");
    let out_dir = temp.path().join("identical-out");
    let clock_svg =
        lucide_svg("  <circle cx=\"12\" cy=\"12\" r=\"10\" />\n  <path d=\"M12 6v6l4 2\" />");

    write_zip(
        &archive,
        &[
            ("lucide-1.89.0/icons/clock.svg", clock_svg.as_bytes()),
            ("lucide-1.89.0/icons/clock.json", STANDARD_JSON.as_bytes()),
            ("lucide-1.89.0/icons/clock-4.svg", clock_svg.as_bytes()),
            ("lucide-1.89.0/icons/clock-4.json", STANDARD_JSON.as_bytes()),
        ],
    );

    let report = import_lucide(&archive, &out_dir).expect("identical drawings import cleanly");
    assert_eq!(
        report,
        ImportedLucide {
            converted: 2,
            ..ImportedLucide::default()
        }
    );

    let files = read_dir_files(&out_dir);
    assert_eq!(
        files.keys().map(String::as_str).collect::<Vec<_>>(),
        ["clock.svg", "clock_4.svg"]
    );
    assert_eq!(
        files["clock.svg"], files["clock_4.svg"],
        "identical drawings must share identical canonical bytes"
    );
    for name in ["clock.svg", "clock_4.svg"] {
        let bytes = &files[name];
        assert!(
            bytes.ends_with(b"\n") && !bytes.ends_with(b"\n\n"),
            "{name} must end with a single LF"
        );
        assert_normalized_svg(name, bytes, &["cx=\"12\"", "r=\"10\"", "d=\"M12 6v6l4 2\""]);
    }
}

#[test]
fn excludes_lucide_ellipsis_so_zeds_ellipsis_wins() {
    let temp = tempdir();
    let archive = temp.path().join("ellipsis.zip");
    let out_dir = temp.path().join("ellipsis-out");
    let calendar_svg = lucide_svg(CALENDAR_CHILDREN);
    let ellipsis_svg = lucide_svg(
        "  <circle cx=\"12\" cy=\"12\" r=\"1\" />\n  <circle cx=\"19\" cy=\"12\" r=\"1\" />\n  <circle cx=\"5\" cy=\"12\" r=\"1\" />",
    );

    write_zip(
        &archive,
        &[
            ("lucide-1.89.0/icons/calendar.svg", calendar_svg.as_bytes()),
            (
                "lucide-1.89.0/icons/calendar.json",
                STANDARD_JSON.as_bytes(),
            ),
            ("lucide-1.89.0/icons/ellipsis.svg", ellipsis_svg.as_bytes()),
            (
                "lucide-1.89.0/icons/ellipsis.json",
                STANDARD_JSON.as_bytes(),
            ),
        ],
    );

    let report = import_lucide(&archive, &out_dir).expect("import with ellipsis succeeds");
    assert_eq!(
        report,
        ImportedLucide {
            converted: 1,
            zed_collisions: 1,
            ..ImportedLucide::default()
        }
    );
    let files = read_dir_files(&out_dir);
    assert_eq!(
        files.keys().map(String::as_str).collect::<Vec<_>>(),
        ["calendar.svg"],
        "Lucide's ellipsis must be left out in favor of Zed's assets/icons/ellipsis.svg"
    );
}

#[test]
fn mid_publish_failure_rolls_back_previous_output_and_removes_staging_dir() {
    let temp = tempdir();
    let archive = temp.path().join("rollback.zip");
    let out_dir = temp.path().join("rollback-out");
    fs::create_dir_all(&out_dir).unwrap();

    // `a_existing.svg` sorts before `b_blocked.svg`, so publish replaces
    // `a_existing.svg` first and then fails when `b_blocked.svg` is a directory.
    let prev_a = b"previous a_existing svg\n";
    let prev_stale = b"previous stale svg\n";
    let prev_notice = b"previous notice\n";
    let prev_blocker_file = b"keep blocker directory intact\n";
    fs::write(out_dir.join("a_existing.svg"), prev_a).unwrap();
    fs::write(out_dir.join("stale_keep.svg"), prev_stale).unwrap();
    fs::write(out_dir.join("NOTICE"), prev_notice).unwrap();
    let blocker = out_dir.join("b_blocked.svg");
    fs::create_dir(&blocker).unwrap();
    fs::write(blocker.join("keep.txt"), prev_blocker_file).unwrap();

    let svg = lucide_svg(CALENDAR_CHILDREN);
    write_zip(
        &archive,
        &[
            ("lucide-1.89.0/icons/a-existing.svg", svg.as_bytes()),
            (
                "lucide-1.89.0/icons/a-existing.json",
                STANDARD_JSON.as_bytes(),
            ),
            ("lucide-1.89.0/icons/b-blocked.svg", svg.as_bytes()),
            (
                "lucide-1.89.0/icons/b-blocked.json",
                STANDARD_JSON.as_bytes(),
            ),
        ],
    );

    let err = import_lucide(&archive, &out_dir)
        .expect_err("publishing over an existing directory must fail");
    assert!(
        matches!(err, ImportLucideError::Io(_)),
        "expected ImportLucideError::Io on mid-publish failure, got: {err:?}"
    );

    let mut entries: Vec<String> = fs::read_dir(&out_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    assert_eq!(
        entries,
        [
            "NOTICE",
            "a_existing.svg",
            "b_blocked.svg",
            "stale_keep.svg"
        ],
        "rollback must leave no staging folder or extra files behind"
    );
    assert_eq!(
        fs::read(out_dir.join("a_existing.svg")).unwrap(),
        prev_a,
        "previously replaced file must be restored after mid-publish failure"
    );
    assert_eq!(
        fs::read(out_dir.join("stale_keep.svg")).unwrap(),
        prev_stale,
        "stale files must remain untouched after mid-publish failure"
    );
    assert_eq!(
        fs::read(out_dir.join("NOTICE")).unwrap(),
        prev_notice,
        "NOTICE must remain intact after mid-publish failure"
    );
    assert!(
        blocker.is_dir(),
        "blocking directory must stay a directory after rollback"
    );
    assert_eq!(
        fs::read(blocker.join("keep.txt")).unwrap(),
        prev_blocker_file
    );
}

#[test]
fn partial_release_archive_is_refused_for_repository_destination_and_converts_elsewhere() {
    let temp = tempdir();
    let partial_zip = temp
        .path()
        .join(format!("lucide-icons-{LUCIDE_VERSION}.zip"));
    let calendar_svg = lucide_svg(CALENDAR_CHILDREN);
    write_zip(
        &partial_zip,
        &[
            ("icons/", b""),
            ("icons/calendar.svg", calendar_svg.as_bytes()),
            ("icons/calendar.json", STANDARD_JSON.as_bytes()),
        ],
    );

    let repo = xtask::repository();
    let repo_lucide = repo.join("crates/yard_ui/assets/lucide");
    let repo_catalog = repo.join("crates/yard_ui/src/icon/catalog.rs");
    let snapshot_dir_names = |dir: &Path| -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let before_names = snapshot_dir_names(&repo_lucide);
    let before_notice = fs::read(repo_lucide.join("NOTICE")).unwrap();
    let before_calendar = fs::read(repo_lucide.join("calendar.svg")).unwrap();
    let before_catalog = fs::read(&repo_catalog).unwrap();

    let assert_repo_unchanged = |context: &str| {
        assert_eq!(
            snapshot_dir_names(&repo_lucide),
            before_names,
            "{context}: repository assets/lucide entries must not change"
        );
        assert_eq!(
            fs::read(repo_lucide.join("NOTICE")).unwrap(),
            before_notice,
            "{context}: repository Lucide NOTICE must not change"
        );
        assert_eq!(
            fs::read(repo_lucide.join("calendar.svg")).unwrap(),
            before_calendar,
            "{context}: repository calendar.svg must not change"
        );
        assert_eq!(
            fs::read(&repo_catalog).unwrap(),
            before_catalog,
            "{context}: repository catalog.rs must not change"
        );
    };

    // 1. Default repository destination via CLI (`OUT_DIR` omitted).
    let default_cli = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(&repo)
        .args(["import-lucide", partial_zip.to_str().unwrap()])
        .output()
        .expect("xtask binary runs");
    assert!(
        !default_cli.status.success(),
        "default CLI import must refuse a partial archive with a wrong digest"
    );
    let default_stderr = String::from_utf8_lossy(&default_cli.stderr);
    assert!(
        default_stderr.contains("pinned") || default_stderr.contains("SHA-256"),
        "expected refusal mentioning pinned archive or SHA-256, got stderr:\n{default_stderr}"
    );
    assert_repo_unchanged("CLI default destination");

    // 2. Explicit repository destination via library API (direct and normalized alias).
    let err = import_lucide(&partial_zip, &repo_lucide)
        .expect_err("explicit repository destination must refuse a partial archive");
    assert!(
        matches!(err, ImportLucideError::UnpinnedArchive),
        "expected ImportLucideError::UnpinnedArchive, got: {err:?}"
    );
    assert_repo_unchanged("library explicit destination");

    let aliased_repo_lucide = repo.join("crates/yard_ui/assets/icons/../lucide");
    let err = import_lucide(&partial_zip, &aliased_repo_lucide)
        .expect_err("aliased repository destination must refuse a partial archive");
    assert!(
        matches!(err, ImportLucideError::UnpinnedArchive),
        "expected ImportLucideError::UnpinnedArchive for aliased path, got: {err:?}"
    );
    assert_repo_unchanged("library aliased destination");

    // 3. Explicit repository destination via CLI.
    let explicit_cli = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(&repo)
        .args([
            "import-lucide",
            partial_zip.to_str().unwrap(),
            repo_lucide.to_str().unwrap(),
        ])
        .output()
        .expect("xtask binary runs");
    assert!(
        !explicit_cli.status.success(),
        "explicit CLI repository import must refuse a partial archive with a wrong digest"
    );
    assert_repo_unchanged("CLI explicit destination");

    // 4. The exact same partial archive converts cleanly into a separate folder.
    let scratch_out = temp.path().join("scratch-lucide");
    let report = import_lucide(&partial_zip, &scratch_out)
        .expect("partial release archive must still convert into a non-repository folder");
    assert_eq!(
        report,
        ImportedLucide {
            converted: 1,
            ..ImportedLucide::default()
        }
    );
    let files = read_dir_files(&scratch_out);
    assert_eq!(
        files.keys().map(String::as_str).collect::<Vec<_>>(),
        ["calendar.svg"]
    );
    assert_normalized_svg(
        "calendar.svg",
        &files["calendar.svg"],
        &["d=\"M8 2v4\"", "d=\"M3 10h18\""],
    );

    let cli_scratch_out = temp.path().join("cli-scratch-lucide");
    let scratch_cli = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(&repo)
        .args([
            "import-lucide",
            partial_zip.to_str().unwrap(),
            cli_scratch_out.to_str().unwrap(),
        ])
        .output()
        .expect("xtask binary runs");
    assert!(
        scratch_cli.status.success(),
        "CLI must convert partial archive into a non-repository folder:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&scratch_cli.stdout),
        String::from_utf8_lossy(&scratch_cli.stderr)
    );
    assert_eq!(read_dir_files(&cli_scratch_out), files);
}

#[test]
fn refuses_digit_leading_stem_in_archive_and_writes_nothing() {
    let temp = tempdir();
    let good_svg = lucide_svg(CALENDAR_CHILDREN);
    for bad_stem in ["0-arrow", "1bad"] {
        let zip_path = temp.path().join(format!("digit-{bad_stem}.zip"));
        let out_dir = temp.path().join(format!("digit-{bad_stem}-out"));
        let svg_entry = format!("lucide-1.89.0/icons/{bad_stem}.svg");
        let json_entry = format!("lucide-1.89.0/icons/{bad_stem}.json");
        write_zip(
            &zip_path,
            &[
                (&svg_entry, good_svg.as_bytes()),
                (&json_entry, STANDARD_JSON.as_bytes()),
            ],
        );
        let err = import_lucide(&zip_path, &out_dir)
            .expect_err("digit-leading icon stem must be refused");
        assert!(
            matches!(err, ImportLucideError::InvalidArchive(_)),
            "expected InvalidArchive for digit-leading stem `{bad_stem}`, got: {err:?}"
        );
        assert!(
            !out_dir.exists(),
            "refused digit-leading stem `{bad_stem}` must write nothing"
        );
    }
}

const PREV_NOTICE: &[u8] = b"Lucide notice sentinel\n";
const PREV_CALENDAR_SVG: &[u8] = b"<svg><!-- previous calendar --></svg>\n";
const PREV_STALE_SVG: &[u8] = b"<svg><!-- previous stale --></svg>\n";
const PREV_CATALOG: &[u8] = b"// previous catalog sentinel\n";

struct FixtureYardUi {
    root: PathBuf,
    zed_icons: PathBuf,
    bundled_lucide: PathBuf,
    catalog: PathBuf,
}

impl FixtureYardUi {
    fn create(root: PathBuf) -> Self {
        let zed_icons = root.join("assets/icons");
        let bundled_lucide = root.join("assets/lucide");
        let catalog = root.join("src/icon/catalog.rs");

        fs::create_dir_all(&zed_icons).unwrap();
        let repo_zed_icons = xtask::repository().join("crates/yard_ui/assets/icons");
        for entry in fs::read_dir(&repo_zed_icons).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() {
                fs::copy(entry.path(), zed_icons.join(entry.file_name())).unwrap();
            }
        }

        fs::create_dir_all(&bundled_lucide).unwrap();
        fs::write(bundled_lucide.join("NOTICE"), PREV_NOTICE).unwrap();
        fs::write(bundled_lucide.join("calendar.svg"), PREV_CALENDAR_SVG).unwrap();
        fs::write(bundled_lucide.join("stale_keep.svg"), PREV_STALE_SVG).unwrap();

        fs::create_dir_all(catalog.parent().unwrap()).unwrap();
        fs::write(&catalog, PREV_CATALOG).unwrap();

        Self {
            root,
            zed_icons,
            bundled_lucide,
            catalog,
        }
    }

    fn expected_initial_lucide_files() -> BTreeMap<String, Vec<u8>> {
        BTreeMap::from([
            ("NOTICE".to_owned(), PREV_NOTICE.to_vec()),
            ("calendar.svg".to_owned(), PREV_CALENDAR_SVG.to_vec()),
            ("stale_keep.svg".to_owned(), PREV_STALE_SVG.to_vec()),
        ])
    }

    fn assert_unchanged(&self, context: &str) {
        assert_eq!(
            read_dir_files(&self.bundled_lucide),
            Self::expected_initial_lucide_files(),
            "{context}: fixture assets/lucide files must remain unchanged"
        );
        assert_eq!(
            fs::read(&self.catalog).unwrap(),
            PREV_CATALOG,
            "{context}: fixture src/icon/catalog.rs must remain unchanged"
        );
    }
}

fn sha256_hex(path: &Path) -> String {
    let bytes = fs::read(path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
    format!("{:x}", Sha256::digest(&bytes))
}

#[test]
fn bundled_seam_refuses_wrong_digest_and_updates_svgs_and_catalog_with_matching_digest() {
    let temp = tempdir();
    let yard_ui = FixtureYardUi::create(temp.path().join("yard-ui"));

    let archive = temp
        .path()
        .join(format!("lucide-icons-{LUCIDE_VERSION}.zip"));
    let calendar_svg = lucide_svg(CALENDAR_CHILDREN);
    let brain_svg = lucide_svg(BRAIN_CIRCUIT_CHILDREN);
    write_zip(
        &archive,
        &[
            ("icons/", b""),
            ("icons/calendar.svg", calendar_svg.as_bytes()),
            ("icons/calendar.json", STANDARD_JSON.as_bytes()),
            ("icons/brain-circuit.svg", brain_svg.as_bytes()),
            ("icons/brain-circuit.json", STANDARD_JSON.as_bytes()),
        ],
    );

    let actual_digest = sha256_hex(&archive);
    let wrong_digest = "0".repeat(64);
    assert_ne!(actual_digest, wrong_digest);

    // 1. Direct bundled destination with wrong digest is refused; nothing changes.
    let err = import_lucide_for_test(
        &archive,
        &yard_ui.bundled_lucide,
        &yard_ui.root,
        &wrong_digest,
    )
    .expect_err("bundled destination must refuse wrong digest");
    assert!(
        matches!(err, ImportLucideError::UnpinnedArchive),
        "expected ImportLucideError::UnpinnedArchive, got: {err:?}"
    );
    yard_ui.assert_unchanged("wrong digest direct bundled destination");

    // 2. Explicit aliased bundled destination with wrong digest is also refused; nothing changes.
    let aliased_bundled = yard_ui.root.join("assets/icons/../lucide");
    let err = import_lucide_for_test(&archive, &aliased_bundled, &yard_ui.root, &wrong_digest)
        .expect_err("aliased bundled destination must refuse wrong digest");
    assert!(
        matches!(err, ImportLucideError::UnpinnedArchive),
        "expected ImportLucideError::UnpinnedArchive for aliased path, got: {err:?}"
    );
    yard_ui.assert_unchanged("wrong digest aliased bundled destination");

    // 3. Separate scratch destination still converts without matching the bundled digest
    //    and leaves the bundled tree untouched.
    let scratch_out = temp.path().join("scratch-lucide");
    let scratch_report =
        import_lucide_for_test(&archive, &scratch_out, &yard_ui.root, &wrong_digest)
            .expect("non-bundled scratch destination must not require the bundled pin");
    assert_eq!(
        scratch_report,
        ImportedLucide {
            converted: 2,
            ..ImportedLucide::default()
        }
    );
    let scratch_files = read_dir_files(&scratch_out);
    assert_eq!(
        scratch_files.keys().map(String::as_str).collect::<Vec<_>>(),
        ["brain_circuit.svg", "calendar.svg"]
    );
    yard_ui.assert_unchanged("scratch import leaves fixture bundled tree untouched");

    // 4. Matching digest updates both the bundled SVGs and src/icon/catalog.rs.
    let report = import_lucide_for_test(
        &archive,
        &yard_ui.bundled_lucide,
        &yard_ui.root,
        &actual_digest,
    )
    .expect("matching digest must update bundled SVGs and catalog");
    assert_eq!(
        report,
        ImportedLucide {
            converted: 2,
            ..ImportedLucide::default()
        }
    );

    let mut bundled_files = read_dir_files(&yard_ui.bundled_lucide);
    assert_eq!(
        bundled_files.remove("NOTICE").as_deref(),
        Some(PREV_NOTICE),
        "bundled update must preserve NOTICE"
    );
    assert_eq!(
        bundled_files, scratch_files,
        "bundled SVGs must match normalized output and prune stale SVGs"
    );

    let catalog = fs::read_to_string(&yard_ui.catalog).unwrap();
    assert!(
        catalog
            .starts_with("// Generated by `cargo xtask import-lucide <archive>`. Do not edit.\n"),
        "catalog must start with generated header:\n{catalog}"
    );
    for expected in [
        "        BrainCircuit, \"brain_circuit\", \"lucide\";\n",
        "        Calendar, \"calendar\", \"lucide\";\n",
        "        Check, \"check\", \"icons\";\n",
        "        Ellipsis, \"ellipsis\", \"icons\";\n",
        "    keycaps {\n",
        "        \"delete\";\n",
        "        \"tab\";\n",
    ] {
        assert!(
            catalog.contains(expected),
            "generated catalog missing expected entry `{expected}`:\n{catalog}"
        );
    }
    assert!(
        !catalog.contains("Delete, \"delete\""),
        "Zed keycaps must stay asset-only and not appear in icons {{}}:\n{catalog}"
    );

    // 5. Matching digest through an explicit aliased bundled path updates both SVGs and catalog.
    let yard_ui_alias = FixtureYardUi::create(temp.path().join("yard-ui-alias"));
    let alias_dest = yard_ui_alias.root.join("assets/icons/../lucide");
    let alias_report =
        import_lucide_for_test(&archive, &alias_dest, &yard_ui_alias.root, &actual_digest)
            .expect("matching digest via aliased bundled path must update SVGs and catalog");
    assert_eq!(alias_report, report);
    assert_eq!(
        read_dir_files(&yard_ui_alias.bundled_lucide),
        read_dir_files(&yard_ui.bundled_lucide)
    );
    assert_eq!(
        fs::read(&yard_ui_alias.catalog).unwrap(),
        catalog.as_bytes(),
        "aliased bundled path must generate the exact same catalog"
    );
}

#[test]
fn bundled_seam_refuses_zed_svg_directory_and_missing_keycap_with_nothing_written() {
    let temp = tempdir();
    let archive = temp.path().join("lucide-1.89.0.zip");
    build_valid_fixture_zip(&archive);
    let digest = sha256_hex(&archive);

    // 1. A directory named `*.svg` in assets/icons is refused with nothing written.
    let yard_ui_dir = FixtureYardUi::create(temp.path().join("yard-ui-svg-dir"));
    let bad_zed_dir = yard_ui_dir.zed_icons.join("scratch.svg");
    fs::create_dir(&bad_zed_dir).unwrap();

    let err = import_lucide_for_test(
        &archive,
        &yard_ui_dir.bundled_lucide,
        &yard_ui_dir.root,
        &digest,
    )
    .expect_err("directory named *.svg in Zed icons folder must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidZedSource { ref path, .. } if path == &bad_zed_dir),
        "expected ImportLucideError::InvalidZedSource for `scratch.svg`, got: {err:?}"
    );
    yard_ui_dir.assert_unchanged("Zed *.svg directory refusal (bundled)");

    let fresh_out_dir = temp.path().join("fresh-out-svg-dir");
    let err = import_lucide_for_test(&archive, &fresh_out_dir, &yard_ui_dir.root, &digest)
        .expect_err("directory named *.svg in Zed icons folder must be refused for scratch output");
    assert!(
        matches!(err, ImportLucideError::InvalidZedSource { ref path, .. } if path == &bad_zed_dir),
        "expected ImportLucideError::InvalidZedSource for `scratch.svg`, got: {err:?}"
    );
    assert!(
        !fresh_out_dir.exists(),
        "refused Zed *.svg directory must write nothing to fresh out_dir"
    );

    // 2. A missing required Zed keycap (`delete.svg`, which the archive also carries)
    //    is refused with nothing written.
    let yard_ui_keycap = FixtureYardUi::create(temp.path().join("yard-ui-missing-keycap"));
    let missing_keycap = yard_ui_keycap.zed_icons.join("delete.svg");
    fs::remove_file(&missing_keycap).unwrap();

    let err = import_lucide_for_test(
        &archive,
        &yard_ui_keycap.bundled_lucide,
        &yard_ui_keycap.root,
        &digest,
    )
    .expect_err("missing Zed keycap must be refused");
    assert!(
        matches!(
            err,
            ImportLucideError::InvalidZedSource { ref path, reason }
                if path == &missing_keycap && reason.contains("keycap")
        ),
        "expected ImportLucideError::InvalidZedSource for missing keycap `delete.svg`, got: {err:?}"
    );
    yard_ui_keycap.assert_unchanged("missing Zed keycap refusal (bundled)");

    let fresh_out_keycap = temp.path().join("fresh-out-missing-keycap");
    let err = import_lucide_for_test(&archive, &fresh_out_keycap, &yard_ui_keycap.root, &digest)
        .expect_err("missing Zed keycap must be refused for scratch output");
    assert!(
        matches!(err, ImportLucideError::InvalidZedSource { ref path, .. } if path == &missing_keycap),
        "expected ImportLucideError::InvalidZedSource for missing keycap, got: {err:?}"
    );
    assert!(
        !fresh_out_keycap.exists(),
        "refused missing Zed keycap must write nothing to fresh out_dir"
    );
}

#[test]
fn bundled_seam_catalog_is_byte_identical_across_runs() {
    let temp = tempdir();
    let yard_ui = FixtureYardUi::create(temp.path().join("yard-ui"));
    let archive = temp.path().join("lucide-1.89.0.zip");
    build_valid_fixture_zip(&archive);
    let digest = sha256_hex(&archive);

    let expected_report = ImportedLucide {
        converted: 3,
        deprecated: 1,
        aliases: 1,
        zed_duplicates: 2,
        zed_collisions: 2,
    };

    let first_report =
        import_lucide_for_test(&archive, &yard_ui.bundled_lucide, &yard_ui.root, &digest)
            .expect("first bundled seam import succeeds");
    assert_eq!(first_report, expected_report);

    let first_svgs = read_dir_files(&yard_ui.bundled_lucide);
    let first_catalog = fs::read(&yard_ui.catalog).unwrap();
    let catalog_text = std::str::from_utf8(&first_catalog).unwrap();
    for expected in [
        "        ArrowDown01, \"arrow_down_0_1\", \"lucide\";\n",
        "        BrainCircuit, \"brain_circuit\", \"lucide\";\n",
        "        Calendar, \"calendar\", \"lucide\";\n",
        "        Check, \"check\", \"icons\";\n",
        "        Ellipsis, \"ellipsis\", \"icons\";\n",
    ] {
        assert!(
            catalog_text.contains(expected),
            "expected `{expected}` in generated catalog:\n{catalog_text}"
        );
    }
    for excluded in ["SwissFranc", "\"arrow_down_01\"", "\"x\", \"lucide\""] {
        assert!(
            !catalog_text.contains(excluded),
            "excluded entry `{excluded}` must not appear in generated catalog:\n{catalog_text}"
        );
    }

    // Dirty the output before the second run to confirm regeneration replaces both SVGs and catalog.
    fs::write(
        yard_ui.bundled_lucide.join("stale_second_run.svg"),
        b"<svg/>",
    )
    .unwrap();
    fs::write(&yard_ui.catalog, b"// modified before second run\n").unwrap();

    let second_report =
        import_lucide_for_test(&archive, &yard_ui.bundled_lucide, &yard_ui.root, &digest)
            .expect("second bundled seam import succeeds");
    assert_eq!(second_report, expected_report);

    assert_eq!(
        fs::read(&yard_ui.catalog).unwrap(),
        first_catalog,
        "generated catalog must match byte for byte across runs"
    );
    assert_eq!(
        read_dir_files(&yard_ui.bundled_lucide),
        first_svgs,
        "bundled SVGs and NOTICE must match byte for byte across runs"
    );
}

#[test]
fn bundled_seam_refuses_pascal_case_collision_self_and_digit_leading_stems() {
    let temp = tempdir();
    let arrow_svg = lucide_svg(ARROW_DOWN_0_1_CHILDREN);
    let calendar_svg = lucide_svg(CALENDAR_CHILDREN);

    // 1. PascalCase collision (`arrow-down-0-1` and `arrow-down-01` both canonical -> `ArrowDown01`).
    let collision_yard_ui = FixtureYardUi::create(temp.path().join("yard-ui-collision"));
    let collision_zip = temp.path().join("pascal-collision.zip");
    write_zip(
        &collision_zip,
        &[
            (
                "lucide-1.89.0/icons/arrow-down-0-1.svg",
                arrow_svg.as_bytes(),
            ),
            (
                "lucide-1.89.0/icons/arrow-down-0-1.json",
                STANDARD_JSON.as_bytes(),
            ),
            (
                "lucide-1.89.0/icons/arrow-down-01.svg",
                arrow_svg.as_bytes(),
            ),
            (
                "lucide-1.89.0/icons/arrow-down-01.json",
                STANDARD_JSON.as_bytes(),
            ),
        ],
    );
    let collision_digest = sha256_hex(&collision_zip);
    let err = import_lucide_for_test(
        &collision_zip,
        &collision_yard_ui.bundled_lucide,
        &collision_yard_ui.root,
        &collision_digest,
    )
    .expect_err("PascalCase variant collision must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(ref reason) if reason.contains("ArrowDown01")),
        "expected ImportLucideError::InvalidArchive naming ArrowDown01, got: {err:?}"
    );
    collision_yard_ui.assert_unchanged("PascalCase collision refusal");

    // 2. `self` stem (`Self` is a Rust keyword and invalid enum variant).
    let self_yard_ui = FixtureYardUi::create(temp.path().join("yard-ui-self"));
    let self_zip = temp.path().join("self-stem.zip");
    write_zip(
        &self_zip,
        &[
            ("lucide-1.89.0/icons/self.svg", calendar_svg.as_bytes()),
            ("lucide-1.89.0/icons/self.json", STANDARD_JSON.as_bytes()),
        ],
    );
    let self_digest = sha256_hex(&self_zip);
    let err = import_lucide_for_test(
        &self_zip,
        &self_yard_ui.bundled_lucide,
        &self_yard_ui.root,
        &self_digest,
    )
    .expect_err("`self` stem must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(ref reason) if reason.contains("Self")),
        "expected ImportLucideError::InvalidArchive naming Self, got: {err:?}"
    );
    self_yard_ui.assert_unchanged("`self` stem refusal");

    // 3a. Digit-leading stem in a pinned archive targeting the bundled destination.
    let digit_archive_yard_ui = FixtureYardUi::create(temp.path().join("yard-ui-digit-archive"));
    let digit_zip = temp.path().join("digit-stem.zip");
    write_zip(
        &digit_zip,
        &[
            ("lucide-1.89.0/icons/0-arrow.svg", calendar_svg.as_bytes()),
            ("lucide-1.89.0/icons/0-arrow.json", STANDARD_JSON.as_bytes()),
        ],
    );
    let digit_digest = sha256_hex(&digit_zip);
    let err = import_lucide_for_test(
        &digit_zip,
        &digit_archive_yard_ui.bundled_lucide,
        &digit_archive_yard_ui.root,
        &digit_digest,
    )
    .expect_err("digit-leading stem in archive must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(_)),
        "expected ImportLucideError::InvalidArchive for digit-leading archive stem, got: {err:?}"
    );
    digit_archive_yard_ui.assert_unchanged("digit-leading archive stem refusal");

    // 3b. Digit-leading stem in the Zed icons folder (exercises render_catalog's stem check).
    let digit_zed_yard_ui = FixtureYardUi::create(temp.path().join("yard-ui-digit-zed"));
    fs::write(
        digit_zed_yard_ui.zed_icons.join("0_digit.svg"),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\" viewBox=\"0 0 16 16\"><path d=\"M2 2h12\"/></svg>\n",
    )
    .unwrap();
    let valid_zip = temp.path().join("valid-for-zed-digit.zip");
    write_zip(
        &valid_zip,
        &[
            ("lucide-1.89.0/icons/calendar.svg", calendar_svg.as_bytes()),
            (
                "lucide-1.89.0/icons/calendar.json",
                STANDARD_JSON.as_bytes(),
            ),
        ],
    );
    let valid_digest = sha256_hex(&valid_zip);
    let err = import_lucide_for_test(
        &valid_zip,
        &digit_zed_yard_ui.bundled_lucide,
        &digit_zed_yard_ui.root,
        &valid_digest,
    )
    .expect_err("digit-leading stem in Zed icons folder must be refused");
    assert!(
        matches!(err, ImportLucideError::InvalidArchive(ref reason) if reason.contains("0_digit.svg")),
        "expected ImportLucideError::InvalidArchive naming 0_digit.svg, got: {err:?}"
    );
    digit_zed_yard_ui.assert_unchanged("digit-leading Zed stem refusal");
}

#[test]
fn bundled_seam_catalog_publish_failure_after_svg_staging_rolls_back_svgs_and_catalog() {
    let temp = tempdir();
    let calendar_svg = lucide_svg(CALENDAR_CHILDREN);
    let brain_svg = lucide_svg(BRAIN_CIRCUIT_CHILDREN);
    let archive = temp.path().join("catalog-publish-fail.zip");
    write_zip(
        &archive,
        &[
            (
                "lucide-1.89.0/icons/brain-circuit.svg",
                brain_svg.as_bytes(),
            ),
            (
                "lucide-1.89.0/icons/brain-circuit.json",
                STANDARD_JSON.as_bytes(),
            ),
            ("lucide-1.89.0/icons/calendar.svg", calendar_svg.as_bytes()),
            (
                "lucide-1.89.0/icons/calendar.json",
                STANDARD_JSON.as_bytes(),
            ),
        ],
    );
    let digest = sha256_hex(&archive);

    // 1. Replace src/icon/catalog.rs with a directory so SVG staging, SVG publish
    //    (add brain_circuit.svg, replace calendar.svg), and stale SVG removal
    //    (stale_keep.svg) all run before catalog publish fails.
    let yard_ui = FixtureYardUi::create(temp.path().join("yard-ui-catalog-dir"));
    let catalog_keep = b"keep catalog directory intact\n";
    fs::remove_file(&yard_ui.catalog).unwrap();
    fs::create_dir(&yard_ui.catalog).unwrap();
    fs::write(yard_ui.catalog.join("keep.txt"), catalog_keep).unwrap();

    let err = import_lucide_for_test(&archive, &yard_ui.bundled_lucide, &yard_ui.root, &digest)
        .expect_err("publishing catalog over a directory must fail");
    assert!(
        matches!(err, ImportLucideError::Io(_)),
        "expected ImportLucideError::Io on catalog publish failure, got: {err:?}"
    );

    assert_eq!(
        read_dir_files(&yard_ui.bundled_lucide),
        FixtureYardUi::expected_initial_lucide_files(),
        "rollback after catalog publish failure must restore previous SVGs, remove new SVGs, keep NOTICE, and clean staging"
    );
    assert!(
        yard_ui.catalog.is_dir(),
        "blocking catalog directory must remain a directory after rollback"
    );
    assert_eq!(
        fs::read(yard_ui.catalog.join("keep.txt")).unwrap(),
        catalog_keep,
        "contents inside blocking catalog directory must remain intact"
    );

    // 2. When an SVG publish fails mid-way on the bundled destination, both
    //    previous SVGs and the previous regular catalog.rs file survive intact.
    let yard_ui_svg_fail = FixtureYardUi::create(temp.path().join("yard-ui-svg-mid-fail"));
    let svg_blocker = yard_ui_svg_fail.bundled_lucide.join("calendar.svg");
    fs::remove_file(&svg_blocker).unwrap();
    fs::create_dir(&svg_blocker).unwrap();
    let blocker_keep = b"keep calendar blocker dir\n";
    fs::write(svg_blocker.join("keep.txt"), blocker_keep).unwrap();

    let err = import_lucide_for_test(
        &archive,
        &yard_ui_svg_fail.bundled_lucide,
        &yard_ui_svg_fail.root,
        &digest,
    )
    .expect_err("mid-SVG publish failure on bundled destination must fail");
    assert!(
        matches!(err, ImportLucideError::Io(_)),
        "expected ImportLucideError::Io on mid-SVG publish failure, got: {err:?}"
    );

    let mut entries: Vec<String> = fs::read_dir(&yard_ui_svg_fail.bundled_lucide)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    assert_eq!(
        entries,
        ["NOTICE", "calendar.svg", "stale_keep.svg"],
        "mid-SVG rollback must remove newly published brain_circuit.svg and staging dir"
    );
    assert_eq!(
        fs::read(yard_ui_svg_fail.bundled_lucide.join("NOTICE")).unwrap(),
        PREV_NOTICE
    );
    assert_eq!(
        fs::read(yard_ui_svg_fail.bundled_lucide.join("stale_keep.svg")).unwrap(),
        PREV_STALE_SVG
    );
    assert!(svg_blocker.is_dir());
    assert_eq!(
        fs::read(svg_blocker.join("keep.txt")).unwrap(),
        blocker_keep
    );
    assert_eq!(
        fs::read(&yard_ui_svg_fail.catalog).unwrap(),
        PREV_CATALOG,
        "previous regular catalog.rs file must remain intact after bundled rollback"
    );
}
