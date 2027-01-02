#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(super) use macos::{Native, ensure_initialized, init};

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub(super) use windows::Native;

#[cfg(not(target_os = "macos"))]
pub(super) fn init() -> Result<(), super::SpellcheckUnavailable> {
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
mod unsupported {
    use super::super::{SpellcheckUnavailable, languages::Languages};
    use std::ops::Range;

    pub(crate) enum Native {}

    impl Native {
        pub fn new() -> Result<Self, SpellcheckUnavailable> {
            Err(SpellcheckUnavailable::UnsupportedSystem)
        }

        pub fn languages(&mut self) -> Result<Languages, SpellcheckUnavailable> {
            match *self {}
        }

        pub fn resolve(&mut self, _: &str) -> Result<(), SpellcheckUnavailable> {
            match *self {}
        }

        pub fn check(
            &mut self,
            _: isize,
            _: &str,
            _: &str,
        ) -> Result<Vec<Range<usize>>, SpellcheckUnavailable> {
            match *self {}
        }

        pub fn suggest(
            &mut self,
            _: isize,
            _: &str,
            _: &str,
            _: Range<usize>,
        ) -> Result<Vec<String>, SpellcheckUnavailable> {
            match *self {}
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub(super) use unsupported::Native;
#[cfg(any(target_os = "windows", test, feature = "test-support"))]
mod windows_errors;
#[cfg(any(test, feature = "test-support"))]
pub use windows_errors::collect_windows_spelling_errors;
#[cfg(all(target_os = "windows", not(any(test, feature = "test-support"))))]
pub(super) use windows_errors::collect_windows_spelling_errors;

#[cfg(target_os = "linux")]
pub(super) use super::hunspell::Native;
