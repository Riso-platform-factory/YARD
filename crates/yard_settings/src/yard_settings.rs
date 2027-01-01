//! Typed settings sections and their published values.

#![cfg_attr(not(test), deny(clippy::let_underscore_must_use))]

pub mod edit;
mod schema;
pub use schema::*;
mod sections;
pub use sections::*;
mod write;
pub use write::*;

mod policy;
pub use policy::*;

mod proxy;
pub use proxy::{ProxyProblem, proxy_problem};
