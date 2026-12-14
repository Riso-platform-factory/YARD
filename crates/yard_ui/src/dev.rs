pub mod forced_colors;
pub use forced_colors::init;
#[cfg(feature = "test-support")]
pub use forced_colors::set_system_forced_colors_for_test;
