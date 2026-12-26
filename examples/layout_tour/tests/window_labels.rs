use gpui::{AnyWindowHandle, TestAppContext, VisualTestContext, WindowHandle, WindowOptions, px};
use yard_shell as shell;

#[gpui::test]
fn each_window_draws_its_own_user_layer_count(cx: &mut TestAppContext) {
    if std::env::var_os("LAYOUT_TOUR_WINDOW_LABELS_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "each_window_draws_its_own_user_layer_count",
                "--nocapture",
            ])
            .env("LAYOUT_TOUR", "user-layer")
            .env("LAYOUT_TOUR_WINDOW_LABELS_CHILD", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let extension = cx.update(|cx| {
        yard_ui::init(cx);
        let ext = shell::Extension::new(cx, "layout_tour").unwrap();
        layout_tour::init(cx, &ext);
        ext
    });
    let (first_slot, second_slot) = cx.update(|cx| {
        let first_task = cx.open_window(WindowOptions::default(), shell::new_shell);
        let second_task = cx.open_window(WindowOptions::default(), shell::new_shell);
        let first_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let second_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let (f, s) = (first_slot.clone(), second_slot.clone());
        cx.spawn(async move |_| {
            *f.borrow_mut() = Some(first_task.await);
            *s.borrow_mut() = Some(second_task.await);
        })
        .detach();
        (first_slot, second_slot)
    });
    cx.run_until_parked();
    let first = first_slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    let second = second_slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    first
        .update(cx, |_, window, cx| {
            extension.add(window, cx, "extra", "layout_tour.card", "left", "children");
        })
        .unwrap();
    second
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    for (window, selector) in [(first, "USER-LAYER-1"), (second, "USER-LAYER-0")] {
        draw(window, cx);
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        assert!(visual.debug_bounds(selector).is_some());
    }
}

fn draw(window: WindowHandle<shell::Shell>, cx: &mut TestAppContext) {
    cx.simulate_window_resize(window.into(), gpui::size(px(1200.), px(600.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}
