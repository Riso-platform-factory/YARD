#![allow(clippy::disallowed_methods, reason = "tour fixtures")]

use std::{fs, io, path::Path};
use yard_paths::{Paths, write_atomic};
use yard_product::Product;

pub fn init(product: Product) {
    let Ok(case) = std::env::var("MIGRATE_TOUR") else {
        return;
    };
    let _group = tracing::info_span!("migrate-tour-init", case).entered();
    let home_variable = product.home_variable();
    if !std::env::var_os(&home_variable).is_some_and(|home| !home.is_empty()) {
        tracing::warn!("MIGRATE_TOUR needs an explicit {home_variable}");
        return;
    }
    let paths = Paths::from_env(&product);
    let state = paths.state_file();
    let window = paths.window_file();
    let result = match case.as_str() {
        "newer" => write_atomic(&state, br#"{"version":99,"windows":[]}"#)
            .and_then(|()| write_atomic(&window, br#"{"version":99}"#)),
        "corrupt" => write_atomic(&state, b"not JSON"),
        "old" => write_atomic(&state, br#"{"version":0,"windows":[]}"#),
        "clean" => remove(&state).and(remove(&window)),
        _ => {
            tracing::warn!("unknown migration tour case");
            return;
        }
    };
    if let Err(error) = result {
        tracing::error!(%error, "could not prepare the migration tour");
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
