#![cfg(any(target_os = "linux", target_os = "freebsd"))]

use std::{env, fs, path::PathBuf, process::Command};
use yard_paths::{Origin, Paths};
use yard_product::Product;

#[test]
fn cache_dir_uses_xdg_cache_home() {
    // A child process can set a controlled environment before the test harness starts.
    const CHILD: &str = "YARD_CACHE_DIR_TEST_CHILD";
    let product = Product {
        name: "Cache Dir Test",
        version: "0",
        identifier: "test.yard.cache-dir",
    };
    if env::var_os(CHILD).is_some() {
        let paths = Paths::from_env(&product);
        let cache = PathBuf::from(env::var_os("XDG_CACHE_HOME").unwrap());
        let config = PathBuf::from(env::var_os("XDG_CONFIG_HOME").unwrap());
        assert_eq!(paths.origin(), Origin::Platform);
        assert_eq!(paths.cache_dir(), cache.join("cache-dir-test"));
        assert_eq!(paths.config_dir(), config.join("cache-dir-test"));
        return;
    }

    let root = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(root.path()).unwrap();
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", "cache_dir_uses_xdg_cache_home"])
        .env(CHILD, "1")
        .env_remove(product.home_variable())
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
