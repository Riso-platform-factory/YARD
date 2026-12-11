use super::super::{
    SpellcheckUnavailable,
    languages::Languages,
    ranges::{MAX_RESULTS, utf8_char_range},
};
use super::collect_windows_spelling_errors;
use std::{collections::HashMap, ops::Range};
use windows::{
    Win32::{
        Foundation::{REGDB_E_CLASSNOTREG, S_FALSE},
        Globalization::{
            GetUserPreferredUILanguages, ISpellChecker, ISpellCheckerFactory, MUI_LANGUAGE_NAME,
            SpellCheckerFactory,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize, IEnumString,
        },
    },
    core::{PCWSTR, PWSTR},
};

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: created after a successful CoInitializeEx on this same worker.
        unsafe { CoUninitialize() };
    }
}

pub(crate) struct Native {
    checkers: HashMap<String, ISpellChecker>,
    factory: ISpellCheckerFactory,
    // Drop COM objects before closing the apartment.
    _apartment: Apartment,
}

impl Native {
    pub fn new() -> Result<Self, SpellcheckUnavailable> {
        // SAFETY: on the dedicated worker thread. No COM pointer leaves it.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }.map_err(failed)?;
        let apartment = Apartment;
        // SAFETY: COM is initialized and the requested interface matches the factory.
        let factory = unsafe { CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(|err| {
                if err.code() == REGDB_E_CLASSNOTREG {
                    SpellcheckUnavailable::UnsupportedSystem
                } else {
                    SpellcheckUnavailable::Failed
                }
            })?;
        Ok(Self {
            checkers: HashMap::new(),
            factory,
            _apartment: apartment,
        })
    }

    pub fn languages(&mut self) -> Result<Languages, SpellcheckUnavailable> {
        // SAFETY: the factory belongs to this apartment and returns an owned enumerator.
        let languages = unsafe { self.factory.SupportedLanguages() }.map_err(failed)?;
        Ok(Languages {
            installed: collect_strings(&languages, usize::MAX)?,
            preferred: preferred_languages().unwrap_or_default(),
            ordered: false,
        })
    }

    fn checker(&mut self, language: &str) -> Result<&ISpellChecker, SpellcheckUnavailable> {
        use std::collections::hash_map::Entry;
        match self.checkers.entry(language.to_owned()) {
            Entry::Occupied(entry) => Ok(entry.into_mut()),
            Entry::Vacant(entry) => {
                let tag = wide(language);
                // SAFETY: the tag is nul-terminated and lives through the call.
                let checker = unsafe { self.factory.CreateSpellChecker(PCWSTR(tag.as_ptr())) }
                    .map_err(failed)?;
                Ok(entry.insert(checker))
            }
        }
    }

    pub fn resolve(&mut self, language: &str) -> Result<(), SpellcheckUnavailable> {
        self.checker(language).map(|_| ())
    }

    pub fn check(
        &mut self,
        _: isize,
        language: &str,
        text: &str,
    ) -> Result<Vec<Range<usize>>, SpellcheckUnavailable> {
        // Replace embedded nuls with a separating character of the same UTF-16 length.
        let text = wide(text);
        // SAFETY: the text is nul-terminated and lives through the call.
        let errors =
            unsafe { self.checker(language)?.Check(PCWSTR(text.as_ptr())) }.map_err(failed)?;
        collect_windows_spelling_errors(
            || {
                let mut error = None;
                // SAFETY: the enumerator writes one owned interface to this out parameter.
                let result = unsafe { errors.Next(&mut error) };
                (result.0, error)
            },
            |error| {
                // SAFETY: this interface is alive in the current apartment.
                unsafe {
                    Ok((
                        error.StartIndex().map_err(failed)?,
                        error.Length().map_err(failed)?,
                    ))
                }
            },
        )
    }

    pub fn suggest(
        &mut self,
        _: isize,
        language: &str,
        text: &str,
        range: Range<usize>,
    ) -> Result<Vec<String>, SpellcheckUnavailable> {
        let Some(word) = utf8_char_range(text, range).filter(|word| !word.contains('\0')) else {
            return Ok(Vec::new());
        };
        let word = wide(word);
        // SAFETY: the word is nul-terminated and lives through the call.
        let suggestions =
            unsafe { self.checker(language)?.Suggest(PCWSTR(word.as_ptr())) }.map_err(failed)?;
        collect_strings(&suggestions, MAX_RESULTS)
    }
}

fn failed(_: windows::core::Error) -> SpellcheckUnavailable {
    SpellcheckUnavailable::Failed
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16()
        .map(|unit| if unit == 0 { u16::from(b' ') } else { unit })
        .chain(std::iter::once(0))
        .collect()
}

fn collect_strings(
    strings: &IEnumString,
    limit: usize,
) -> Result<Vec<String>, SpellcheckUnavailable> {
    let mut values = Vec::new();
    for _ in 0..limit {
        let mut out = [PWSTR::null()];
        // SAFETY: Next writes at most one COM-allocated string into this buffer.
        let result = unsafe { strings.Next(&mut out, None) };
        let [value] = out;
        let string = if value.is_null() {
            None
        } else {
            // SAFETY: a non-null value from IEnumString is nul-terminated and freed once here.
            unsafe {
                let string = value.to_string();
                CoTaskMemFree(Some(value.0.cast()));
                string.ok()
            }
        };
        result.ok().map_err(failed)?;
        if result == S_FALSE || value.is_null() {
            break;
        }
        if let Some(string) = string {
            values.push(string);
        }
    }
    Ok(values)
}

fn preferred_languages() -> windows::core::Result<Vec<String>> {
    let mut count = 0;
    let mut size = 0;
    // SAFETY: query the buffer size, then provide a writable buffer of that length.
    unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut size)? };
    let mut buffer = vec![0; size as usize];
    unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut size,
        )?;
    }
    Ok(buffer
        .split(|unit| *unit == 0)
        .filter(|tag| !tag.is_empty())
        .filter_map(|tag| String::from_utf16(tag).ok())
        .collect())
}
