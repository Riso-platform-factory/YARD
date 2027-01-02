//! Tests for showing the application through `yard::ShowApp` and `yard_shell::show_app`.

use gpui::{AnyWindowHandle, MenuItem, TestAppContext, VisualTestContext, WindowOptions};
use image::{ImageFormat, Rgba, RgbaImage};
use std::{cell::Cell, io::Cursor, rc::Rc};
use yard_shell::{self as shell, Extension, Tray, TrayBackend, TrayIcon};

fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let image = RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 255]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
        .expect("encoding test PNG must succeed");
    bytes
}

fn open_shell_window(cx: &mut TestAppContext) -> gpui::WindowHandle<shell::Shell> {
    let window = {
        let open = cx.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        cx.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(640.), gpui::px(480.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
}

fn activate_window(handle: AnyWindowHandle, cx: &mut TestAppContext) {
    handle
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

fn deactivate_window(handle: AnyWindowHandle, cx: &mut TestAppContext) {
    let mut visual = VisualTestContext::from_window(handle, cx);
    visual.deactivate_window();
    drop(visual);
    cx.run_until_parked();
}

fn install_sync_reopen_handler(cx: &mut TestAppContext) -> Rc<Cell<usize>> {
    let calls = Rc::new(Cell::new(0usize));
    let calls_in_handler = calls.clone();
    cx.update(|cx| {
        shell::set_reopen_handler(cx, move |cx| {
            calls_in_handler.set(calls_in_handler.get() + 1);
            let task = cx.open_window(WindowOptions::default(), shell::new_shell);
            cx.spawn(async move |_| {
                task.await.unwrap();
            })
            .detach();
        });
    });
    calls
}

#[gpui::test]
fn active_window_stays_active_and_no_window_is_added(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    cx.update(shell::init);
    let reopen_calls = install_sync_reopen_handler(cx);

    let first: AnyWindowHandle = open_shell_window(cx).into();
    let second: AnyWindowHandle = open_shell_window(cx).into();
    activate_window(second, cx);
    assert_eq!(cx.update(|cx| cx.active_window()), Some(second));

    cx.update(|cx| cx.dispatch_action(&shell::ShowApp));
    cx.run_until_parked();

    assert_eq!(cx.update(|cx| cx.windows()), vec![first, second]);
    assert_eq!(cx.update(|cx| cx.active_window()), Some(second));
    assert_eq!(reopen_calls.get(), 0);
}

#[gpui::test]
fn with_three_inactive_windows_most_recently_active_comes_to_front_then_prior(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    cx.update(shell::init);

    let first: AnyWindowHandle = open_shell_window(cx).into();
    let second: AnyWindowHandle = open_shell_window(cx).into();
    let third: AnyWindowHandle = open_shell_window(cx).into();

    activate_window(second, cx);
    activate_window(third, cx);
    deactivate_window(third, cx);
    assert_eq!(cx.update(|cx| cx.active_window()), None);
    assert_eq!(cx.update(|cx| cx.windows()), vec![first, second, third]);

    cx.update(|cx| cx.dispatch_action(&shell::ShowApp));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| cx.active_window()),
        Some(third),
        "most recently active window must come to the front"
    );
    assert_eq!(cx.update(|cx| cx.windows()), vec![first, second, third]);

    // Deactivate before closing so the test platform does not keep a stale active handle.
    deactivate_window(third, cx);
    third
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.active_window()), None);
    assert_eq!(cx.update(|cx| cx.windows()), vec![first, second]);

    cx.update(|cx| cx.dispatch_action(&shell::ShowApp));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| cx.active_window()),
        Some(second),
        "after closing the most recently active window, the previously active window must come to the front"
    );

    deactivate_window(second, cx);
    second
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.active_window()), None);
    assert_eq!(cx.update(|cx| cx.windows()), vec![first]);

    cx.update(|cx| cx.dispatch_action(&shell::ShowApp));
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.active_window()), Some(first));
}

#[gpui::test]
fn with_windows_that_were_never_active_the_first_window_comes_to_front(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    cx.update(shell::init);

    let first: AnyWindowHandle = open_shell_window(cx).into();
    let second: AnyWindowHandle = open_shell_window(cx).into();
    let third: AnyWindowHandle = open_shell_window(cx).into();
    assert_eq!(cx.update(|cx| cx.active_window()), None);

    cx.update(|cx| cx.dispatch_action(&shell::ShowApp));
    cx.run_until_parked();

    assert_eq!(cx.update(|cx| cx.windows()), vec![first, second, third]);
    assert_eq!(
        cx.update(|cx| cx.active_window()),
        Some(first),
        "with no window ever activated, the first open window must come to the front"
    );
}

#[gpui::test]
fn with_no_window_reopen_handler_runs_and_opens_one_window(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    cx.update(shell::init);
    let reopen_calls = install_sync_reopen_handler(cx);
    assert!(cx.update(|cx| cx.windows().is_empty()));

    cx.update(|cx| cx.dispatch_action(&shell::ShowApp));
    cx.run_until_parked();

    assert_eq!(reopen_calls.get(), 1);
    assert_eq!(cx.update(|cx| cx.windows().len()), 1);
}

#[gpui::test]
fn show_app_inside_window_update_neither_panics_nor_is_lost(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    cx.update(shell::init);

    let first: AnyWindowHandle = open_shell_window(cx).into();
    assert_eq!(cx.update(|cx| cx.active_window()), None);

    first
        .update(cx, |_, _, cx| {
            shell::show_app(cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| cx.active_window()),
        Some(first),
        "calling show_app inside the target window's update must activate it"
    );

    let second: AnyWindowHandle = open_shell_window(cx).into();
    activate_window(second, cx);
    deactivate_window(second, cx);
    assert_eq!(cx.update(|cx| cx.active_window()), None);

    first
        .update(cx, |_, _, cx| {
            shell::show_app(cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| cx.active_window()),
        Some(second),
        "calling show_app inside another window's update must activate the most recently active window"
    );
}

#[gpui::test]
fn tray_menu_and_icon_click_show_or_reopen_the_application(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    cx.update(shell::init);
    let backend = TrayBackend::memory();
    let reopen_calls = install_sync_reopen_handler(cx);

    cx.update(|cx| {
        shell::set_tray_backend(cx, backend.clone());
        let ext = Extension::new(cx, "notes").unwrap();
        let icon = png_bytes(16, 16);
        ext.set_tray(
            Tray::new(TrayIcon::png(&icon))
                .menu(vec![MenuItem::action("Show Notes", shell::ShowApp)]),
            cx,
        )
        .unwrap();
        ext.on_tray_activate(cx, shell::show_app);
    });

    let first: AnyWindowHandle = open_shell_window(cx).into();
    let second: AnyWindowHandle = open_shell_window(cx).into();
    activate_window(second, cx);
    deactivate_window(second, cx);
    assert_eq!(cx.update(|cx| cx.active_window()), None);

    backend.simulate_menu(&[0]);
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.windows()), vec![first, second]);
    assert_eq!(cx.update(|cx| cx.active_window()), Some(second));
    assert_eq!(reopen_calls.get(), 0);

    deactivate_window(second, cx);
    backend.simulate_activate();
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.windows()), vec![first, second]);
    assert_eq!(cx.update(|cx| cx.active_window()), Some(second));
    assert_eq!(reopen_calls.get(), 0);

    deactivate_window(second, cx);
    second
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    first
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(cx.update(|cx| cx.windows().is_empty()));

    backend.simulate_menu(&[0]);
    cx.run_until_parked();
    assert_eq!(reopen_calls.get(), 1);
    assert_eq!(cx.update(|cx| cx.windows().len()), 1);

    let reopened = cx.update(|cx| cx.windows()[0]);
    reopened
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(cx.update(|cx| cx.windows().is_empty()));

    backend.simulate_activate();
    cx.run_until_parked();
    assert_eq!(reopen_calls.get(), 2);
    assert_eq!(cx.update(|cx| cx.windows().len()), 1);
}
