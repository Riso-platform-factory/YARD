//! App-local translation catalogs and language settings.

mod catalog;
#[doc(hidden)]
pub use catalog::set_system_locale_for_tests;
pub use catalog::*;

#[cfg(feature = "dev")]
mod dev;
#[cfg(feature = "dev")]
pub use dev::init;
#[cfg(feature = "dev")]
pub use dev::*;
