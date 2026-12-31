use gpui::{Menu, MenuItem, TestAppContext};
use image::{ImageFormat, Rgba, RgbaImage};
use std::{
    cell::{Cell, RefCell},
    io::Cursor,
    rc::Rc,
};
use yard_shell::{self as shell, Extension, Tray, TrayBackend, TrayError, TrayIcon, TrayStatus};

gpui::actions!(tray_status_test, [Open]);

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let image = RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 255]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .expect("encoding test PNG must succeed");
    bytes
}

#[gpui::test]
fn tray_status_tracks_lifecycle_and_ownership(cx: &mut TestAppContext) {
    let backend = TrayBackend::memory();
    let (owner, other) = cx.update(|cx| {
        shell::set_tray_backend(cx, backend.clone());
        (
            Extension::new(cx, "owner").unwrap(),
            Extension::new(cx, "other").unwrap(),
        )
    });

    assert_eq!(cx.read(|cx| owner.tray_status(cx)), None);
    assert_eq!(cx.read(|cx| other.tray_status(cx)), None);

    let icon = png_bytes(16, 16);
    cx.update(|cx| owner.set_tray(Tray::new(TrayIcon::png(&icon)).tooltip("Owner"), cx))
        .unwrap();

    // Immediately after set_tray, before draining async delivery.
    assert_eq!(cx.read(|cx| owner.tray_status(cx)), Some(TrayStatus::Shown));
    assert_eq!(cx.read(|cx| other.tray_status(cx)), None);

    assert_eq!(
        cx.update(|cx| other.set_tray(Tray::new(TrayIcon::png(&icon)).tooltip("Other"), cx)),
        Err(TrayError::AlreadyOwned)
    );
    assert_eq!(cx.read(|cx| owner.tray_status(cx)), Some(TrayStatus::Shown));
    assert_eq!(cx.read(|cx| other.tray_status(cx)), None);

    cx.update(|cx| owner.remove_tray(cx));
    assert_eq!(cx.read(|cx| owner.tray_status(cx)), None);
    assert_eq!(cx.read(|cx| other.tray_status(cx)), None);

    cx.update(|cx| other.set_tray(Tray::new(TrayIcon::png(&icon)).tooltip("Other"), cx))
        .unwrap();
    assert_eq!(cx.read(|cx| owner.tray_status(cx)), None);
    assert_eq!(cx.read(|cx| other.tray_status(cx)), Some(TrayStatus::Shown));
}

#[gpui::test]
fn on_tray_status_delivers_after_set_tray_deduplicates_and_skips_updates(cx: &mut TestAppContext) {
    let backend = TrayBackend::memory();
    let seen: Rc<RefCell<Vec<TrayStatus>>> = Rc::new(RefCell::new(Vec::new()));
    let ext = cx.update(|cx| {
        shell::set_tray_backend(cx, backend.clone());
        let ext = Extension::new(cx, "notes").unwrap();
        let seen = seen.clone();
        ext.on_tray_status(cx, move |status, _| {
            seen.borrow_mut().push(status);
        });
        ext
    });

    let icon = png_bytes(16, 16);
    cx.update(|cx| {
        ext.set_tray(
            Tray::new(TrayIcon::png(&icon))
                .tooltip("Notes")
                .menu(vec![MenuItem::action("Open", Open)]),
            cx,
        )
        .unwrap();
        assert!(
            seen.borrow().is_empty(),
            "on_tray_status must run after set_tray returns, not during it"
        );
    });

    cx.run_until_parked();
    assert_eq!(*seen.borrow(), vec![TrayStatus::Shown]);

    // Updating the icon does not invoke on_tray_status again.
    cx.update(|cx| {
        ext.set_tray(
            Tray::new(TrayIcon::png(&icon))
                .tooltip("Notes updated")
                .menu(vec![MenuItem::submenu(
                    Menu::new("More").items(vec![MenuItem::action("Open", Open)]),
                )]),
            cx,
        )
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*seen.borrow(), vec![TrayStatus::Shown]);

    // Repeating the current status does not fire; each change fires once.
    backend.simulate_status(TrayStatus::Shown);
    cx.run_until_parked();
    assert_eq!(*seen.borrow(), vec![TrayStatus::Shown]);

    backend.simulate_status(TrayStatus::Waiting);
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), Some(TrayStatus::Waiting));
    assert_eq!(*seen.borrow(), vec![TrayStatus::Shown, TrayStatus::Waiting]);

    backend.simulate_status(TrayStatus::Waiting);
    cx.run_until_parked();
    assert_eq!(*seen.borrow(), vec![TrayStatus::Shown, TrayStatus::Waiting]);

    backend.simulate_status(TrayStatus::Shown);
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), Some(TrayStatus::Shown));
    assert_eq!(
        *seen.borrow(),
        vec![TrayStatus::Shown, TrayStatus::Waiting, TrayStatus::Shown]
    );

    backend.simulate_status(TrayStatus::Failed);
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), Some(TrayStatus::Failed));
    assert_eq!(
        *seen.borrow(),
        vec![
            TrayStatus::Shown,
            TrayStatus::Waiting,
            TrayStatus::Shown,
            TrayStatus::Failed
        ]
    );

    backend.simulate_status(TrayStatus::Failed);
    cx.run_until_parked();
    assert_eq!(
        *seen.borrow(),
        vec![
            TrayStatus::Shown,
            TrayStatus::Waiting,
            TrayStatus::Shown,
            TrayStatus::Failed
        ]
    );
}

#[gpui::test]
fn on_tray_status_replaces_previous_handler(cx: &mut TestAppContext) {
    let backend = TrayBackend::memory();
    let first: Rc<RefCell<Vec<TrayStatus>>> = Rc::new(RefCell::new(Vec::new()));
    let second: Rc<RefCell<Vec<TrayStatus>>> = Rc::new(RefCell::new(Vec::new()));

    let ext = cx.update(|cx| {
        shell::set_tray_backend(cx, backend.clone());
        let ext = Extension::new(cx, "notes").unwrap();
        let first = first.clone();
        ext.on_tray_status(cx, move |status, _| {
            first.borrow_mut().push(status);
        });
        ext
    });

    let icon = png_bytes(16, 16);
    cx.update(|cx| ext.set_tray(Tray::new(TrayIcon::png(&icon)), cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(*first.borrow(), vec![TrayStatus::Shown]);
    assert!(second.borrow().is_empty());

    cx.update(|cx| {
        let second = second.clone();
        ext.on_tray_status(cx, move |status, _| {
            second.borrow_mut().push(status);
        });
    });

    backend.simulate_status(TrayStatus::Waiting);
    cx.run_until_parked();
    assert_eq!(
        *first.borrow(),
        vec![TrayStatus::Shown],
        "replaced status handler must not run again"
    );
    assert_eq!(*second.borrow(), vec![TrayStatus::Waiting]);
}

#[gpui::test]
fn removed_icon_and_new_owner_never_notify_old_owner_handler(cx: &mut TestAppContext) {
    let backend = TrayBackend::memory();
    let alpha_seen: Rc<RefCell<Vec<TrayStatus>>> = Rc::new(RefCell::new(Vec::new()));
    let beta_seen: Rc<RefCell<Vec<TrayStatus>>> = Rc::new(RefCell::new(Vec::new()));

    let (alpha, beta) = cx.update(|cx| {
        shell::set_tray_backend(cx, backend.clone());
        let alpha = Extension::new(cx, "alpha").unwrap();
        let beta = Extension::new(cx, "beta").unwrap();
        let alpha_seen = alpha_seen.clone();
        alpha.on_tray_status(cx, move |status, _| {
            alpha_seen.borrow_mut().push(status);
        });
        let beta_seen = beta_seen.clone();
        beta.on_tray_status(cx, move |status, _| {
            beta_seen.borrow_mut().push(status);
        });
        (alpha, beta)
    });

    let icon = png_bytes(16, 16);
    cx.update(|cx| alpha.set_tray(Tray::new(TrayIcon::png(&icon)), cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(*alpha_seen.borrow(), vec![TrayStatus::Shown]);

    // Queue a status against alpha's icon and remove it before draining.
    backend.simulate_status(TrayStatus::Waiting);
    cx.update(|cx| alpha.remove_tray(cx));
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| alpha.tray_status(cx)), None);
    assert_eq!(*alpha_seen.borrow(), vec![TrayStatus::Shown]);

    cx.update(|cx| beta.set_tray(Tray::new(TrayIcon::png(&icon)), cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(*beta_seen.borrow(), vec![TrayStatus::Shown]);
    assert_eq!(*alpha_seen.borrow(), vec![TrayStatus::Shown]);

    backend.simulate_status(TrayStatus::Waiting);
    cx.run_until_parked();
    assert_eq!(
        *beta_seen.borrow(),
        vec![TrayStatus::Shown, TrayStatus::Waiting]
    );
    assert_eq!(*alpha_seen.borrow(), vec![TrayStatus::Shown]);
}

#[gpui::test]
fn on_tray_status_handler_may_update_remove_and_set_keep_alive(cx: &mut TestAppContext) {
    let backend = TrayBackend::memory();
    let icon_16 = png_bytes(16, 16);
    let icon_24 = png_bytes(24, 24);
    let seen: Rc<RefCell<Vec<TrayStatus>>> = Rc::new(RefCell::new(Vec::new()));
    let removed = Rc::new(Cell::new(false));

    let ext = cx.update(|cx| {
        shell::set_tray_backend(cx, backend.clone());
        let ext = Extension::new(cx, "notes").unwrap();
        let ext_handle = ext.clone();
        let icon_24 = icon_24.clone();
        let seen = seen.clone();
        let removed = removed.clone();
        ext.on_tray_status(cx, move |status, cx| {
            seen.borrow_mut().push(status);
            ext_handle.set_keep_alive(status == TrayStatus::Shown, cx);
            match status {
                TrayStatus::Waiting => {
                    ext_handle
                        .set_tray(
                            Tray::new(TrayIcon::png(&icon_24)).tooltip("Updated from handler"),
                            cx,
                        )
                        .unwrap();
                }
                TrayStatus::Failed => {
                    ext_handle.remove_tray(cx);
                    removed.set(true);
                }
                TrayStatus::Shown => {}
            }
        });
        ext
    });

    cx.update(|cx| ext.set_tray(Tray::new(TrayIcon::png(&icon_16)).tooltip("Initial"), cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(backend.icon_size(), Some((16, 16)));
    assert!(cx.read(shell::has_keep_alive));

    backend.simulate_status(TrayStatus::Waiting);
    cx.run_until_parked();
    assert_eq!(backend.icon_size(), Some((24, 24)));
    assert_eq!(backend.tooltip().as_deref(), Some("Updated from handler"));
    assert!(!cx.read(shell::has_keep_alive));

    backend.simulate_status(TrayStatus::Failed);
    cx.run_until_parked();
    assert!(removed.get());
    assert_eq!(backend.icon_size(), None);
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), None);
    assert!(!cx.read(shell::has_keep_alive));

    backend.simulate_status(TrayStatus::Shown);
    cx.run_until_parked();
    assert_eq!(
        *seen.borrow(),
        vec![TrayStatus::Shown, TrayStatus::Waiting, TrayStatus::Failed]
    );
}

#[gpui::test]
fn status_simulated_before_update_still_arrives_after_update(cx: &mut TestAppContext) {
    let backend = TrayBackend::memory();
    let seen: Rc<RefCell<Vec<TrayStatus>>> = Rc::new(RefCell::new(Vec::new()));

    let ext = cx.update(|cx| {
        shell::set_tray_backend(cx, backend.clone());
        let ext = Extension::new(cx, "notes").unwrap();
        let seen = seen.clone();
        ext.on_tray_status(cx, move |status, _| {
            seen.borrow_mut().push(status);
        });
        ext
    });

    let icon_16 = png_bytes(16, 16);
    let icon_32 = png_bytes(32, 32);
    cx.update(|cx| {
        ext.set_tray(
            Tray::new(TrayIcon::png(&icon_16)).menu(vec![MenuItem::action("Open", Open)]),
            cx,
        )
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(*seen.borrow(), vec![TrayStatus::Shown]);

    // Queue a status change, then replace the menu before draining.
    backend.simulate_status(TrayStatus::Waiting);
    cx.update(|cx| {
        ext.set_tray(
            Tray::new(TrayIcon::png(&icon_32)).menu(vec![MenuItem::action("Again", Open)]),
            cx,
        )
    })
    .unwrap();
    cx.run_until_parked();

    assert_eq!(backend.icon_size(), Some((32, 32)));
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), Some(TrayStatus::Waiting));
    assert_eq!(*seen.borrow(), vec![TrayStatus::Shown, TrayStatus::Waiting]);
}

#[gpui::test]
fn set_tray_after_failed_returns_to_shown_on_memory_backend(cx: &mut TestAppContext) {
    let backend = TrayBackend::memory();
    let seen: Rc<RefCell<Vec<TrayStatus>>> = Rc::new(RefCell::new(Vec::new()));

    let ext = cx.update(|cx| {
        shell::set_tray_backend(cx, backend.clone());
        let ext = Extension::new(cx, "notes").unwrap();
        let seen = seen.clone();
        ext.on_tray_status(cx, move |status, _| {
            seen.borrow_mut().push(status);
        });
        ext
    });

    let icon = png_bytes(16, 16);
    cx.update(|cx| ext.set_tray(Tray::new(TrayIcon::png(&icon)).tooltip("Initial"), cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(*seen.borrow(), vec![TrayStatus::Shown]);

    backend.simulate_status(TrayStatus::Failed);
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), Some(TrayStatus::Failed));
    assert_eq!(*seen.borrow(), vec![TrayStatus::Shown, TrayStatus::Failed]);

    cx.update(|cx| ext.set_tray(Tray::new(TrayIcon::png(&icon)).tooltip("Retry"), cx))
        .unwrap();
    assert_eq!(cx.read(|cx| ext.tray_status(cx)), Some(TrayStatus::Shown));
    cx.run_until_parked();
    assert_eq!(
        *seen.borrow(),
        vec![TrayStatus::Shown, TrayStatus::Failed, TrayStatus::Shown]
    );
}

#[gpui::test]
fn has_keep_alive_follows_status_handler_pattern(cx: &mut TestAppContext) {
    let backend = TrayBackend::memory();
    let ext = cx.update(|cx| {
        shell::set_tray_backend(cx, backend.clone());
        let ext = Extension::new(cx, "notes").unwrap();
        let ext_handle = ext.clone();
        ext.on_tray_status(cx, move |status, cx| {
            ext_handle.set_keep_alive(status == TrayStatus::Shown, cx);
        });
        ext
    });

    assert!(!cx.read(shell::has_keep_alive));

    let icon = png_bytes(16, 16);
    cx.update(|cx| ext.set_tray(Tray::new(TrayIcon::png(&icon)), cx))
        .unwrap();
    cx.run_until_parked();
    assert!(cx.read(shell::has_keep_alive));

    backend.simulate_status(TrayStatus::Waiting);
    cx.run_until_parked();
    assert!(!cx.read(shell::has_keep_alive));

    backend.simulate_status(TrayStatus::Shown);
    cx.run_until_parked();
    assert!(cx.read(shell::has_keep_alive));

    backend.simulate_status(TrayStatus::Failed);
    cx.run_until_parked();
    assert!(!cx.read(shell::has_keep_alive));

    backend.simulate_status(TrayStatus::Shown);
    cx.run_until_parked();
    assert!(cx.read(shell::has_keep_alive));
}
