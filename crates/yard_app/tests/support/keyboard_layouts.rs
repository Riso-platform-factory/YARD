// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{App, KeybindingKeystroke, Menu, MenuItem, OwnedMenuItem};
use std::{
    cell::RefCell,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Init, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{Extension, Quit};

gpui::actions!(layout_probe, [First, Survivor]);
gpui::actions!(layout_other, [Second]);
gpui::actions!(layout_late, [Late]);

pub struct TestPaths {
    root: PathBuf,
    pub paths: Paths,
}

impl TestPaths {
    pub fn with_keymap(content: &str) -> Self {
        static NEXT_PATH: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "yard-keyboard-layouts-{}-{stamp:x}-{}",
            std::process::id(),
            NEXT_PATH.fetch_add(1, Ordering::Relaxed)
        ));
        let paths = Paths::under(&root);
        let keymap = paths.keymap_file();
        fs::create_dir_all(keymap.parent().unwrap()).unwrap();
        fs::write(keymap, content).unwrap();
        Self { root, paths }
    }
}

impl Drop for TestPaths {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn start(cx: &mut App, paths: &Paths, extensions: &[(&'static str, Init)]) {
    yard_app::init_with_backends(
        cx,
        Application {
            product: Product {
                name: "Keyboard Layout Tests",
                version: "0.1.0",
                identifier: "test.yard.keyboardlayouts",
            },
            url_scheme: "keyboardlayouts",
            update_url: "",
            packaging: "",
            window_icon: None,
            bars: yard_app::Bars::default(),
            window: Default::default(),
        },
        paths,
        extensions,
        |product, _| vec![Menu::new(product.name).items(vec![MenuItem::action("Quit", Quit)])],
        &RefCell::new(OpenUrls::default()),
        yard_app::Backends {
            tray_backend: Some(yard_shell::TrayBackend::memory()),
            autostart_backend: Some(yard_shell::AutostartBackend::memory()),
            secret_store: Some(yard_shell::SecretStore::memory()),
        },
    );
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
pub fn assert_menu_installed(cx: &App) {
    let menus = cx.get_menus().expect("the test platform stores its menus");
    assert_eq!(menus.len(), 1);
    assert_eq!(menus[0].name.as_ref(), "Keyboard Layout Tests");
    assert!(matches!(
        menus[0].items.as_slice(),
        [OwnedMenuItem::Action { action, .. }] if action.name() == "yard::Quit"
    ));
}

pub fn first(cx: &mut App, extension: &Extension) {
    extension.bind_keys(cx, &[("ctrl-alt-i", Box::new(First), "Shell")]);
}

pub fn second(cx: &mut App, extension: &Extension) {
    extension.bind_keys(cx, &[("ctrl-alt-j", Box::new(Second), "Shell")]);
}

pub fn simulate_layout_change(cx: &mut App) {
    #[cfg(target_os = "windows")]
    yard_keymap::layout_changed_with(cx, "layout-probe.changed", "Layout Probe", None);
    #[cfg(not(target_os = "windows"))]
    {
        let layout_id = cx.keyboard_layout().id().to_owned();
        yard_keymap::layout_changed_with(cx, &layout_id, "Layout Probe", Some(&[('[', 'ö')]));
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Binding {
    pub keys: Vec<KeybindingKeystroke>,
    pub action: &'static str,
    pub context: Option<String>,
}

pub fn bindings(cx: &App) -> Vec<Binding> {
    cx.key_bindings()
        .borrow()
        .bindings()
        .map(|binding| Binding {
            keys: binding.keystrokes().to_vec(),
            action: binding.action().name(),
            context: binding.predicate().map(|context| context.to_string()),
        })
        .collect()
}
