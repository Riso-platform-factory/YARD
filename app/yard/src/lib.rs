#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

#[cfg(feature = "dev")]
pub mod dev;
pub mod menus;
pub mod startup;
