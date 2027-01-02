//! App-local translation catalogs and language settings.

#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

mod catalog;
mod formats;

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use catalog::set_system_locale_for_tests;
pub use catalog::{
    CatalogError, CatalogLanguage, LanguageSettings, catalog_languages, locale, negotiate,
    on_locale_change, register, search_key, search_key_chars, t, t_count, t_with, try_t,
};
pub use formats::init;
pub use formats::*;
