//! App-local translation catalogs and language settings.

mod catalog;
mod formats;

#[doc(hidden)]
pub use catalog::set_system_locale_for_tests;
pub use catalog::*;
pub use formats::init;
pub use formats::*;
