//! Shared test dictionary fixtures for the Linux Spellbook reader tests (#78 part E).
//!
//! Every dictionary is tiny and written at runtime into a test's `TempDir`; no
//! distribution or LibreOffice dictionary is stored in the repository.

#[cfg(unix)]
use std::path::PathBuf;
use std::{fs, path::Path};

/// "vườnn" decomposed (NFD): v, u + horn, o + horn + grave, n, n (11 UTF-8 bytes).
pub const VUONN_NFD: &str = "vu\u{31B}o\u{31B}\u{300}nn";
/// "vườnn" composed (NFC): v, ư, ờ, n, n (8 UTF-8 bytes).
pub const VUONN_NFC: &str = "v\u{1B0}\u{1EDD}nn";
/// "vườn" composed (NFC).
pub const VUON_NFC: &str = "v\u{1B0}\u{1EDD}n";

/// "tôi" composed (NFC) and decomposed (NFD).
pub const TOI_NFC: &str = "t\u{00F4}i";
pub const TOI_NFD: &str = "to\u{0302}i";

/// "người" composed (NFC) and decomposed (NFD).
pub const NGUOI_NFC: &str = "ng\u{01B0}\u{1EDD}i";
pub const NGUOI_NFD: &str = "ngu\u{031B}o\u{031B}\u{0300}i";

/// "Việt" composed (NFC) and canonical decomposed (NFD: dot below 220 before circumflex 230).
pub const VIET_NFC: &str = "Vi\u{1EC7}t";
pub const VIET_NFD: &str = "Vie\u{0323}\u{0302}t";

/// 64 MiB limit from the contract (`docs/src/development/spellcheck.md`).
pub const MAX_DICTIONARY_BYTES: u64 = 64 * 1024 * 1024;

/// Words included in [`write_english`] (base forms plus pluralized `books`).
pub const ENGLISH_WORDS: &[&str] = &[
    "hello", "world", "book", "books", "don't", "cat", "bat", "hat", "mat", "rat", "sat", "pat",
    "blur",
];

pub fn write_pair(dir: &Path, stem: &str, aff: &[u8], dic: &[u8]) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(format!("{stem}.aff")), aff).unwrap();
    fs::write(dir.join(format!("{stem}.dic")), dic).unwrap();
}

pub fn write_word_list(dir: &Path, stem: &str, words: &[&str]) {
    let aff = "SET UTF-8\nTRY esianrtolcdugmphbyfvkwzqxj'\n";
    let mut dic = format!("{}\n", words.len());
    for word in words {
        dic.push_str(word);
        dic.push('\n');
    }
    write_pair(dir, stem, aff.as_bytes(), dic.as_bytes());
}

/// Small UTF-8 English dictionary with a suffix rule (`book/S` -> `books`),
/// apostrophe word (`don't`), and 7 one-edit neighbors (`cat`..`pat`) for
/// testing the 5-suggestion cap.
pub fn write_english(dir: &Path, stem: &str) {
    let aff = "\
SET UTF-8
TRY cbhrmspateoildnwukvfgxyz'
SFX S Y 1
SFX S 0 s .
";
    let dic = "\
12
hello
world
book/S
don't
cat
bat
hat
mat
rat
sat
pat
blur
";
    write_pair(dir, stem, aff.as_bytes(), dic.as_bytes());
}

/// Small UTF-8 Vietnamese dictionary with composed (NFC) words.
pub fn write_vietnamese(dir: &Path, stem: &str) {
    let aff = "\
SET UTF-8
TRY a\u{0103}\u{00E2}bcd\u{0111}e\u{00EA}ghiklmno\u{00F4}\u{01A1}pqrstu\u{01B0}vxy\u{00E0}\u{00E1}\u{1EA3}\u{00E3}\u{1EA1}\u{00E8}\u{00E9}\u{1EBB}\u{1EBD}\u{1EB9}\u{00EC}\u{00ED}\u{1EC9}\u{0129}\u{1ECB}\u{00F2}\u{00F3}\u{1ECF}\u{00F5}\u{1ECD}\u{00F9}\u{00FA}\u{1EE7}\u{0169}\u{1EE5}\u{1EF3}\u{00FD}\u{1EF7}\u{1EF9}\u{1EF5}
";
    let dic = format!("5\n{TOI_NFC}\n{NGUOI_NFC}\n{VIET_NFC}\ny\u{00EA}u\n{VUON_NFC}\n");
    write_pair(dir, stem, aff.as_bytes(), dic.as_bytes());
}

/// ISO-8859-1 dictionary with Latin-1 bytes (`caf\xe9`, `na\xefve`).
pub fn write_iso8859_1(dir: &Path, stem: &str) {
    let aff = b"SET ISO8859-1\nTRY e\xe9cafni\xefv\n";
    let dic = b"2\ncaf\xe9\nna\xefve\n";
    write_pair(dir, stem, aff, dic);
}

/// UTF-8 dictionary without a `SET` directive (must default to UTF-8).
pub fn write_without_set(dir: &Path, stem: &str) {
    let aff = "TRY eacfhlo\n";
    let dic = "2\nhallo\ncaf\u{00E9}\n";
    write_pair(dir, stem, aff.as_bytes(), dic.as_bytes());
}

/// Dictionary declaring an unknown encoding.
pub fn write_unknown_encoding(dir: &Path, stem: &str, word: &str) {
    let aff = b"SET UNKNOWN-ENCODING-999\n";
    let dic = format!("1\n{word}\n");
    write_pair(dir, stem, aff, dic.as_bytes());
}

/// Dictionary declaring `SET UTF-8` whose `.dic` contains invalid UTF-8 bytes.
pub fn write_invalid_utf8(dir: &Path, stem: &str, word: &str) {
    let aff = b"SET UTF-8\n";
    let mut dic = format!("1\n{word}").into_bytes();
    dic.extend_from_slice(b"\xff\xfe\n");
    write_pair(dir, stem, aff, &dic);
}

/// Dictionary whose `.dic` exceeds the 64 MiB limit (created sparsely so tests stay fast).
pub fn write_oversized_dic(dir: &Path, stem: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(format!("{stem}.aff")), b"SET UTF-8\n").unwrap();
    let dic = fs::File::create(dir.join(format!("{stem}.dic"))).unwrap();
    dic.set_len(MAX_DICTIONARY_BYTES + 1).unwrap();
}

/// Dictionary whose `.aff` exceeds the 64 MiB limit (created sparsely so tests stay fast).
pub fn write_oversized_aff(dir: &Path, stem: &str) {
    fs::create_dir_all(dir).unwrap();
    let aff = fs::File::create(dir.join(format!("{stem}.aff"))).unwrap();
    aff.set_len(MAX_DICTIONARY_BYTES + 1).unwrap();
    fs::write(dir.join(format!("{stem}.dic")), b"1\nhello\n").unwrap();
}

/// Valid UTF-8 dictionary under 64 MiB that Spellbook refuses to parse.
pub fn write_refused_by_spellbook(dir: &Path, stem: &str, word: &str) {
    let aff = "SET UTF-8\nFLAG num\nSFX S Y notanumber\n";
    let dic = format!("1\n{word}/notanumber\n");
    write_pair(dir, stem, aff.as_bytes(), dic.as_bytes());
}

#[cfg(unix)]
pub struct RestoreMode(pub Vec<PathBuf>);

#[cfg(unix)]
impl Drop for RestoreMode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt as _;
        for path in &self.0 {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
        }
    }
}
