#![allow(
    clippy::disallowed_methods,
    reason = "build script, before the application runs"
)]

fn main() {
    yard_build_config::build_script::run()
}
