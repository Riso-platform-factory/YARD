use gpui::{AnyWindowHandle, TestAppContext, VisualTestContext};
use std::{cell::Cell, rc::Rc};
use yard_shell as shell;
use yard_ui::{Toast, ToastKind};

#[gpui::test]
fn toast_actions_can_enqueue_or_hide_without_borrowing_the_layer(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let ext = cx.update(|cx| shell::Extension::new(cx, "actions").unwrap());
    let window = {
        let __yard_open = cx.update(|cx| cx.open_window(Default::default(), shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let overridden_handler = Rc::new(Cell::new(0));
    let old = overridden_handler.clone();
    let enqueue_ext = ext.clone();
    let enqueued = Rc::new(Cell::new(0));
    let ran = enqueued.clone();
    let waiting_ran = Rc::new(Cell::new(0));
    let waiting = waiting_ran.clone();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.show_toast(
                Toast::new(ToastKind::Info, "first")
                    .action("old", move |_, _| old.set(old.get() + 1))
                    .action("enqueue", move |window, cx| {
                        ran.set(ran.get() + 1);
                        enqueue_ext.show_toast(
                            Toast::new(ToastKind::Warning, "enqueued by action"),
                            window,
                            cx,
                        )
                    }),
                window,
                cx,
            );
            ext.show_toast(
                Toast::new(ToastKind::Info, "already waiting")
                    .action("Waiting", move |_, _| waiting.set(waiting.get() + 1)),
                window,
                cx,
            );
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    let action = visual.debug_bounds("TOAST-ACTION").unwrap();
    visual.simulate_click(action.center(), Default::default());
    visual.update(|window, cx| {
        assert!(shell::has_toast(window, cx));
        window.refresh();
        let _ = window.draw(cx);
    });
    assert!(
        visual.debug_bounds("TOAST-ACTION").is_some(),
        "the waiting toast goes first"
    );
    assert_eq!(overridden_handler.get(), 0);
    assert_eq!(enqueued.get(), 1);
    assert_eq!(waiting_ran.get(), 0);
    let waiting_action = visual.debug_bounds("TOAST-ACTION").unwrap();
    visual.simulate_click(waiting_action.center(), Default::default());
    assert_eq!(waiting_ran.get(), 1);
    assert_eq!(enqueued.get(), 1);
    visual.update(|window, cx| {
        assert!(shell::has_toast(window, cx), "the action's toast goes last");
        window.refresh();
        let _ = window.draw(cx);
    });
    assert!(visual.debug_bounds("TOAST-ACTION").is_none());

    let hide_ext = ext.clone();
    visual.update(|window, cx| {
        ext.hide_toast(window, cx);
        ext.show_toast(
            Toast::new(ToastKind::Error, "hide")
                .action("hide", move |window, cx| hide_ext.hide_toast(window, cx)),
            window,
            cx,
        );
        ext.show_toast(Toast::new(ToastKind::Info, "after hide"), window, cx);
        window.refresh();
        let _ = window.draw(cx);
    });
    let action = visual.debug_bounds("TOAST-ACTION").unwrap();
    visual.simulate_click(action.center(), Default::default());
    visual.update(|window, cx| {
        assert!(
            shell::has_toast(window, cx),
            "reentrant hide promotes only once"
        );
        ext.hide_toast(window, cx);
        assert!(!shell::has_toast(window, cx));
    });
}
