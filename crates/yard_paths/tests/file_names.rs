use std::path::Path;
use yard_paths::Paths;

#[test]
fn every_path_under_a_given_home_matches_today() {
    let paths = Paths::under("given");

    assert_eq!(paths.data_file(), Path::new("given/data/data.sqlite"));
    assert_eq!(paths.instance_dir(), Path::new("given/data/instance"));
    assert_eq!(
        paths.instance_socket(),
        Path::new("given/data/instance/instance.sock")
    );
    assert_eq!(
        paths.instance_lock(),
        Path::new("given/data/instance/instance.lock")
    );
    assert_eq!(paths.keymap_file(), Path::new("given/config/keymap.json"));
    assert_eq!(paths.layout_file(), Path::new("given/data/layout.json"));
    assert_eq!(
        paths.named_layout_file("layout_tour.swap"),
        Path::new("given/data/layouts/layout_tour.swap.json")
    );
    assert_eq!(paths.session_file(), Path::new("given/data/session.json"));
    assert_eq!(
        paths.settings_file(),
        Path::new("given/config/settings.json")
    );
    assert_eq!(paths.state_file(), Path::new("given/data/state.json"));
    assert_eq!(paths.store_dir(), Path::new("given/data/store"));
    assert_eq!(paths.themes_dir(), Path::new("given/config/themes"));
    assert_eq!(paths.window_file(), Path::new("given/data/window.json"));
}
