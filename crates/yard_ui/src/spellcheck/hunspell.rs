use super::{
    SpellcheckUnavailable,
    languages::{Languages, canonical},
    ranges::{MAX_RESULTS, utf8_char_range, utf16_range},
};
use encoding_rs::Encoding;
use icu_normalizer::ComposingNormalizerBorrowed;
use spellbook::Dictionary;
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    io::Read,
    ops::Range,
    path::{Path, PathBuf},
    time::Instant,
};
use unicode_segmentation::UnicodeSegmentation as _;

const MAX_BYTES: u64 = 64 * 1024 * 1024;
type Result<T> = std::result::Result<T, SpellcheckUnavailable>;

/// Installed Hunspell locations, in precedence order. Relative paths are ignored.
pub fn hunspell_search_folders(env: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let paths = |key: &str| -> Vec<PathBuf> {
        env(key)
            .map(|v| {
                std::env::split_paths(&v)
                    .filter(|p| p.is_absolute())
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut folders = paths("DICPATH");
    let data_home = env("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".local/share"))
        });
    if let Some(home) = data_home {
        folders.push(home.join("hunspell"));
    }
    let dirs = env("XDG_DATA_DIRS")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| OsString::from("/usr/local/share:/usr/share"));
    for dir in std::env::split_paths(&dirs).filter(|p| p.is_absolute()) {
        for suffix in ["hunspell", "myspell", "myspell/dicts"] {
            folders.push(dir.join(suffix));
        }
    }
    folders
}

/// Preferred locale tags from the POSIX environment, in precedence order.
pub fn hunspell_preferred_languages(env: impl Fn(&str) -> Option<OsString>) -> Vec<String> {
    let mut preferred = Vec::new();
    for key in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(value) = env(key).and_then(|v| v.into_string().ok()) {
            for locale in value.split(':') {
                let tag = locale.split(['.', '@']).next().unwrap_or_default();
                if tag.eq_ignore_ascii_case("c") || tag.eq_ignore_ascii_case("posix") {
                    continue;
                }
                if let Some(tag) = canonical(tag)
                    && !preferred.contains(&tag)
                {
                    preferred.push(tag);
                }
            }
        }
    }
    preferred
}

pub(super) struct Native {
    folders: Vec<PathBuf>,
    preferred: Vec<String>,
    pairs: Option<BTreeMap<String, PathBuf>>,
    dictionaries: BTreeMap<String, Result<Dictionary>>,
}

impl Native {
    #[cfg(target_os = "linux")]
    pub fn new() -> Result<Self> {
        Ok(Self::with_folders(
            hunspell_search_folders(|key| std::env::var_os(key)),
            hunspell_preferred_languages(|key| std::env::var_os(key)),
        ))
    }

    pub fn with_folders(folders: Vec<PathBuf>, preferred: Vec<String>) -> Self {
        Self {
            folders,
            preferred,
            pairs: None,
            dictionaries: BTreeMap::new(),
        }
    }

    fn pairs(&mut self) -> &BTreeMap<String, PathBuf> {
        self.pairs.get_or_insert_with(|| {
            let mut pairs = BTreeMap::new();
            for folder in self.folders.iter().filter(|p| p.is_absolute()) {
                #[allow(clippy::disallowed_methods, reason = "yard-spellcheck worker")]
                let Ok(entries) = fs::read_dir(folder) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().is_none_or(|e| e != "aff") {
                        continue;
                    }
                    let Some(name) = path.file_stem().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    #[allow(clippy::disallowed_methods, reason = "yard-spellcheck worker")]
                    if plain_tag(name) && path.is_file() && path.with_extension("dic").is_file() {
                        pairs.entry(name.to_owned()).or_insert(path);
                    }
                }
            }
            pairs
        })
    }

    pub fn languages(&mut self) -> Result<Languages> {
        Ok(Languages {
            installed: self.pairs().keys().cloned().collect(),
            preferred: self.preferred.clone(),
            ordered: false,
        })
    }

    pub fn resolve(&mut self, language: &str) -> Result<()> {
        self.dictionary(language).map(|_| ())
    }

    fn dictionary(&mut self, language: &str) -> Result<&Dictionary> {
        if !self.dictionaries.contains_key(language) {
            let path = self
                .pairs()
                .get(language)
                .cloned()
                .ok_or(SpellcheckUnavailable::NoLanguage)?;
            let span = tracing::info_span!("spellcheck-load", backend = "linux");
            let _guard = span.enter();
            let started = Instant::now();
            let loaded = load(&path);
            if let Err(reason) = &loaded {
                log::warn!("spellcheck dictionary {language} unavailable: {reason}");
            }
            tracing::debug!(
                result = if loaded.is_ok() {
                    "available"
                } else {
                    "failed"
                },
                elapsed_us = started.elapsed().as_micros() as u64,
                "spellcheck dictionary load finished"
            );
            self.dictionaries.insert(
                language.to_owned(),
                loaded.map_err(|_| SpellcheckUnavailable::Failed),
            );
        } else {
            tracing::trace!("spellcheck dictionary cache hit");
        }
        self.dictionaries
            .get(language)
            .unwrap()
            .as_ref()
            .map_err(|r| *r)
    }

    pub fn check(&mut self, _: isize, language: &str, text: &str) -> Result<Vec<Range<usize>>> {
        let dictionary = self.dictionary(language)?;
        let nfc = ComposingNormalizerBorrowed::new_nfc();
        Ok(text
            .unicode_word_indices()
            .filter(|(_, word)| {
                let normalized = nfc.normalize(word);
                word.len() <= 360 && normalized.len() <= 360 && !dictionary.check(&normalized)
            })
            .take(MAX_RESULTS)
            .map(|(start, word)| utf16_range(text, start..start + word.len()))
            .collect())
    }

    pub fn suggest(
        &mut self,
        _: isize,
        language: &str,
        text: &str,
        range: Range<usize>,
    ) -> Result<Vec<String>> {
        let Some(word) = utf8_char_range(text, range).filter(|w| w.len() <= 360) else {
            return Ok(Vec::new());
        };
        let word = ComposingNormalizerBorrowed::new_nfc().normalize(word);
        if word.len() > 360 {
            return Ok(Vec::new());
        }
        let mut suggestions = Vec::new();
        self.dictionary(language)?.suggest(&word, &mut suggestions);
        Ok(suggestions)
    }
}

fn plain_tag(name: &str) -> bool {
    let mut parts = name.split('_').peekable();
    let language = parts.next().unwrap_or_default();
    let letters = |s: &str| s.bytes().all(|b| b.is_ascii_alphabetic());
    if !(2..=3).contains(&language.len()) || !letters(language) {
        return false;
    }
    if parts.peek().is_some_and(|p| p.len() == 4 && letters(p)) {
        parts.next();
    }
    if let Some(region) = parts.next()
        && !((region.len() == 2 && letters(region))
            || (region.len() == 3 && region.bytes().all(|b| b.is_ascii_digit())))
    {
        return false;
    }
    parts.next().is_none()
}

// Bound the read as well as checking metadata, in case a file grows after opening.
fn read(path: &Path) -> std::result::Result<Vec<u8>, &'static str> {
    #[allow(clippy::disallowed_methods, reason = "yard-spellcheck worker")]
    let file = fs::File::open(path).map_err(|_| "file open failed")?;
    if file.metadata().map_err(|_| "file metadata failed")?.len() > MAX_BYTES {
        return Err("file exceeds 64 MiB size limit");
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "file read failed")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("file exceeds 64 MiB size limit");
    }
    Ok(bytes)
}

fn load(path: &Path) -> std::result::Result<Dictionary, &'static str> {
    let aff = read(path)?;
    let dic = read(&path.with_extension("dic"))?;
    let mut label = "utf-8".to_owned();
    for line in aff
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(&aff)
        .split(|b| *b == b'\n')
    {
        let mut fields = line
            .split(|b| b.is_ascii_whitespace())
            .filter(|f| !f.is_empty());
        if fields.next() == Some(b"SET".as_slice()) {
            label = std::str::from_utf8(fields.next().ok_or("missing SET encoding")?)
                .map_err(|_| "invalid SET encoding")?
                .to_ascii_lowercase();
            break;
        }
    }
    if label.starts_with("iso8859-") {
        label = label.replacen("iso8859-", "iso-8859-", 1);
    }
    if label.starts_with("microsoft-cp") {
        label = label.replacen("microsoft-cp", "windows-", 1);
    }
    let encoding = Encoding::for_label(label.as_bytes()).ok_or("unknown SET encoding")?;
    let aff = encoding
        .decode_without_bom_handling_and_without_replacement(&aff)
        .ok_or("invalid bytes in declared encoding")?;
    let dic = encoding
        .decode_without_bom_handling_and_without_replacement(&dic)
        .ok_or("invalid bytes in declared encoding")?;
    Dictionary::new(&aff, &dic).map_err(|_| "Spellbook dictionary parse refused")
}
