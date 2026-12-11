use super::super::{SpellcheckUnavailable, languages::Languages, ranges::MAX_RESULTS};
use objc2::{MainThreadMarker, rc::autoreleasepool};
use objc2_app_kit::NSSpellChecker;
use objc2_foundation::{NSArray, NSRange, NSString};
use std::{collections::HashMap, ops::Range, ptr, sync::OnceLock};

static INITIALIZED: OnceLock<()> = OnceLock::new();

pub(crate) fn init() -> Result<(), SpellcheckUnavailable> {
    if INITIALIZED.get().is_none() {
        let _main = MainThreadMarker::new().ok_or(SpellcheckUnavailable::Failed)?;
        INITIALIZED.get_or_init(|| {
            autoreleasepool(|_| {
                drop(NSSpellChecker::sharedSpellChecker());
            })
        });
    }
    Ok(())
}

pub(crate) fn ensure_initialized() -> Result<(), SpellcheckUnavailable> {
    INITIALIZED.get().ok_or(SpellcheckUnavailable::Failed)?;
    Ok(())
}

pub(crate) struct Native {
    documents: HashMap<isize, isize>,
}

impl Native {
    pub fn new() -> Result<Self, SpellcheckUnavailable> {
        Ok(Self {
            documents: HashMap::new(),
        })
    }

    pub fn languages(&mut self) -> Result<Languages, SpellcheckUnavailable> {
        Ok(autoreleasepool(|_| {
            let checker = NSSpellChecker::sharedSpellChecker();
            Languages {
                installed: strings(&checker.availableLanguages(), usize::MAX),
                preferred: strings(&checker.userPreferredLanguages(), usize::MAX),
                ordered: true,
            }
        }))
    }

    pub fn resolve(&mut self, _: &str) -> Result<(), SpellcheckUnavailable> {
        Ok(())
    }

    fn document_tag(&mut self, field: isize) -> isize {
        *self
            .documents
            .entry(field)
            .or_insert_with(NSSpellChecker::uniqueSpellDocumentTag)
    }

    pub fn close_document(&mut self, field: isize) {
        if let Some(tag) = self.documents.remove(&field) {
            autoreleasepool(|_| {
                NSSpellChecker::sharedSpellChecker().closeSpellDocumentWithTag(tag)
            });
        }
    }

    pub fn check(
        &mut self,
        field: isize,
        language: &str,
        text: &str,
    ) -> Result<Vec<Range<usize>>, SpellcheckUnavailable> {
        Ok(autoreleasepool(|_| {
            let checker = NSSpellChecker::sharedSpellChecker();
            let tag = self.document_tag(field);
            let text = NSString::from_str(text);
            let language = NSString::from_str(language);
            let mut offset = 0;
            let mut ranges = Vec::new();
            while offset < text.length() && ranges.len() < MAX_RESULTS {
                // SAFETY: the optional out pointer is null. The offset is within the string.
                let range = unsafe {
                    checker.checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(
                        &text, offset as isize, Some(&language), false, tag, ptr::null_mut(),
                    )
                };
                let Some(end) = range.location.checked_add(range.length) else {
                    break;
                };
                if range.length == 0 || range.location < offset || end > text.length() {
                    break;
                }
                ranges.push(range.location..end);
                offset = end;
            }
            ranges
        }))
    }

    pub fn suggest(
        &mut self,
        field: isize,
        language: &str,
        text: &str,
        range: Range<usize>,
    ) -> Result<Vec<String>, SpellcheckUnavailable> {
        Ok(autoreleasepool(|_| {
            let checker = NSSpellChecker::sharedSpellChecker();
            let tag = self.document_tag(field);
            let text = NSString::from_str(text);
            let language = NSString::from_str(language);
            checker
                .guessesForWordRange_inString_language_inSpellDocumentWithTag(
                    NSRange::new(range.start, range.len()),
                    &text,
                    Some(&language),
                    tag,
                )
                .map(|guesses| strings(&guesses, MAX_RESULTS))
                .unwrap_or_default()
        }))
    }
}

fn strings(array: &NSArray<NSString>, limit: usize) -> Vec<String> {
    (0..array.count().min(limit))
        .map(|i| array.objectAtIndex(i).to_string())
        .collect()
}
