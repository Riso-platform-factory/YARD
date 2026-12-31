//! Tests for `yard_log::short_source_location` (C3 batch 7, YARD #173 item 2).

use yard_log::short_source_location;

#[test]
fn keeps_crate_directory_and_path_after_last_src_with_forward_slashes() {
    assert_eq!(
        short_source_location(
            "/Users/x/.cargo/git/checkouts/gpui-1c75/ae35287/crates/gpui/src/executor.rs"
        ),
        "gpui/src/executor.rs"
    );
    assert_eq!(
        short_source_location("crates/yard_ui/src/button.rs"),
        "yard_ui/src/button.rs"
    );
    assert_eq!(
        short_source_location(r"C:\Users\x\.cargo\registry\src\index\smol-2.0\src\lib.rs"),
        "smol-2.0/src/lib.rs"
    );
    assert_eq!(
        short_source_location("/Users/alice/work/src/crates/my_crate/src/sub/mod.rs"),
        "my_crate/src/sub/mod.rs"
    );
    assert_eq!(
        short_source_location(r"C:\Users\alice\src\foo\src\bar.rs"),
        "foo/src/bar.rs"
    );
}

#[test]
fn falls_back_to_file_name_when_there_is_no_src_component() {
    assert_eq!(
        short_source_location("/Users/alice/project/main.rs"),
        "main.rs"
    );
    assert_eq!(short_source_location(r"C:\Users\alice\main.rs"), "main.rs");
    assert_eq!(
        short_source_location("/Users/alice/my_src/file.rs"),
        "file.rs"
    );
    assert_eq!(short_source_location("build.rs"), "build.rs");
}

#[test]
fn never_returns_absolute_paths_or_user_names() {
    let inputs = [
        "/Users/alice/.cargo/git/checkouts/gpui-1c75/ae35287/crates/gpui/src/executor.rs",
        r"C:\Users\alice\.cargo\registry\src\index\smol-2.0\src\lib.rs",
        "/Users/alice/project/main.rs",
        r"C:\Users\alice\main.rs",
    ];
    for input in inputs {
        let short = short_source_location(input);
        assert!(
            !short.starts_with('/'),
            "must not be a Unix absolute path: {input:?} -> {short:?}"
        );
        assert!(
            !short.contains('\\'),
            "must normalize separators to `/`: {input:?} -> {short:?}"
        );
        assert!(
            !(short.len() >= 2 && short.as_bytes()[1] == b':'),
            "must not start with a drive prefix: {input:?} -> {short:?}"
        );
        assert!(
            !short.contains("alice") && !short.contains("Users"),
            "must not leak user directory segments: {input:?} -> {short:?}"
        );
    }
}
