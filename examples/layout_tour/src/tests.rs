use super::*;
use std::{cell::Cell, collections::BTreeMap, rc::Rc};

yard_log_capture::install_before_main!();

fn last_rendered_size(trace: &yard_log_capture::Trace) -> String {
    trace
        .lines()
        .into_iter()
        .filter(|line| line.target.starts_with("layout_tour"))
        .filter_map(|line| line.fields.get("size").cloned())
        .next_back()
        .expect("layout_tour rendered size line")
}

#[gpui::test]
fn the_card_renders_each_measured_size_and_settles(cx: &mut gpui::TestAppContext) {
    cx.update(yard_ui::init);
    let notifications = Rc::new(Cell::new(0));
    yard_log_capture::capture_trace(|trace| {
        let task = cx.update(|cx| {
            let ext = shell::Extension::new(cx, "layout_tour").unwrap();
            let notifications = notifications.clone();
            let ext_for_factory = ext.clone();
            ext.register(
                cx,
                "layout_tour.card",
                &["body"],
                move |node, slots, _, cx| {
                    let card = cx.new(|_| Card {
                        node: node.to_string(),
                        item: None,
                        size: Size::default(),
                        count: 0,
                        slots,
                        ext: ext_for_factory.clone(),
                    });
                    let notifications = notifications.clone();
                    cx.observe(&card, move |_, _| {
                        notifications.set(notifications.get() + 1)
                    })
                    .detach();
                    card.into()
                },
            );
            ext.place_root(cx, "root", "layout_tour.card");
            cx.open_window(gpui::WindowOptions::default(), shell::new_shell)
        });
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        let window = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap();
        for dimensions in [(640., 480.), (900., 600.), (400., 300.)] {
            let size = gpui::size(gpui::px(dimensions.0), gpui::px(dimensions.1));
            cx.simulate_window_resize(window.into(), size);
            let window = gpui::AnyWindowHandle::from(window);
            window
                .update(cx, |_, window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                })
                .unwrap();
            // Only a scheduled after-frame callback may invalidate the stale label.
            let callbacks = window
                .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                .unwrap();
            assert!(
                callbacks > 0,
                "changed bounds must schedule the measured label"
            );
            let body_size = window
                .update(cx, |_, window, cx| {
                    let _ = window.draw(cx);
                    shell::node_bounds(window, cx, "body").unwrap().size
                })
                .unwrap();
            assert_eq!(
                last_rendered_size(trace),
                format!("{} × {}", body_size.width, body_size.height)
            );
            let notices = notifications.get();
            assert_eq!(
                window
                    .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                    .unwrap(),
                0,
                "unchanged bounds schedule no further frame"
            );
            window
                .update(cx, |_, window, cx| {
                    let _ = window.draw(cx);
                })
                .unwrap();
            assert_eq!(
                notifications.get(),
                notices,
                "unchanged bounds do not notify"
            );
            assert_eq!(
                window
                    .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                    .unwrap(),
                0,
                "unchanged measurement schedules no frame"
            );
        }
        visibility_controls_keep_the_count(cx);
        operations_controls_apply_and_refuse_through_clicks(cx);
    });
}

fn visibility_controls_keep_the_count(cx: &mut gpui::TestAppContext) {
    for tabs in [false, true] {
        let mut app = cx.new_app();
        app.update(yard_ui::init);
        let card = Rc::new(std::cell::RefCell::new(None));
        let task = app.update(|cx| {
            let ext = shell::Extension::new(cx, "layout_tour").unwrap();
            let card = card.clone();
            let ext_for_factory = ext.clone();
            ext.register(
                cx,
                "layout_tour.card",
                &["body"],
                move |node, slots, _, cx| {
                    let view = cx.new(|_| Card {
                        node: node.to_string(),
                        item: None,
                        size: Size::default(),
                        count: 0,
                        slots,
                        ext: ext_for_factory.clone(),
                    });
                    if node.as_str() == "b" {
                        *card.borrow_mut() = Some(view.clone());
                    }
                    view.into()
                },
            );
            let buttons = vec![Button::visibility("b")];
            let handle = ext.clone();
            ext.register(cx, "layout_tour.controls", &[], move |_, _, _, cx| {
                cx.new(|_| Controls {
                    starts: None,
                    buttons: buttons.clone(),
                    ext: handle.clone(),
                })
                .into()
            });
            ext.place_root(cx, "root", "yard.row");
            ext.place(cx, "controls", "layout_tour.controls", "root", "children");
            let parent = if tabs {
                ext.place(cx, "right", "yard.tabs", "root", "children");
                "right"
            } else {
                "root"
            };
            for node in ["a", "b"] {
                ext.place(cx, node, "layout_tour.card", parent, "children");
            }
            cx.open_window(gpui::WindowOptions::default(), shell::new_shell)
        });
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        app.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        app.run_until_parked();
        let window = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap();
        app.simulate_window_resize(window.into(), gpui::size(gpui::px(900.), gpui::px(600.)));
        let draw = |app: &mut gpui::TestAppContext| {
            gpui::AnyWindowHandle::from(window)
                .update(app, |_, window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                })
                .unwrap();
        };
        draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        let click = |visual: &mut gpui::VisualTestContext, selector| {
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Default::default());
        };
        if tabs {
            click(&mut visual, "TAB-b");
            draw(&mut app);
        }
        for _ in 0..3 {
            click(&mut visual, "COUNT-b");
            draw(&mut app);
        }
        let card = card.borrow().as_ref().unwrap().clone();
        assert_eq!(app.update(|cx| card.read(cx).count), 3);
        click(&mut visual, "BUTTON-hide b");
        draw(&mut app);
        assert!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::is_hidden(window, cx, "b"))
                .unwrap()
        );
        assert!(visual.debug_bounds("COUNT-b").is_none());
        assert!(visual.debug_bounds("COUNT-a").is_some());
        click(&mut visual, "BUTTON-show b");
        draw(&mut app);
        assert!(
            !gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::is_hidden(window, cx, "b"))
                .unwrap()
        );
        if tabs {
            assert!(visual.debug_bounds("COUNT-b").is_none());
            click(&mut visual, "TAB-b");
            draw(&mut app);
        }
        assert!(visual.debug_bounds("COUNT-b").is_some());
        assert_eq!(app.update(|cx| card.read(cx).count), 3);
    }
}

fn operations_controls_apply_and_refuse_through_clicks(cx: &mut gpui::TestAppContext) {
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let cards = Rc::new(std::cell::RefCell::new(BTreeMap::new()));
    let card_windows = Rc::new(std::cell::RefCell::new(BTreeMap::new()));
    let task = app.update(|cx| {
        let ext = shell::Extension::new(cx, "layout_tour").unwrap();
        let cards = cards.clone();
        let card_windows = card_windows.clone();
        let ext_for_factory = ext.clone();
        ext.register(
            cx,
            "layout_tour.card",
            &["body"],
            move |node, slots, window, cx| {
                card_windows
                    .borrow_mut()
                    .insert(node.to_string(), window.window_handle());
                let view = cx.new(|_| Card {
                    node: node.to_string(),
                    item: None,
                    size: Size::default(),
                    count: 0,
                    slots,
                    ext: ext_for_factory.clone(),
                });
                cards
                    .borrow_mut()
                    .insert(node.to_string(), view.downgrade());
                view.into()
            },
        );
        let buttons = operations_buttons();
        let handle = ext.clone();
        ext.register(cx, "layout_tour.controls", &[], move |_, _, _, cx| {
            cx.new(|_| Controls {
                starts: None,
                buttons: buttons.clone(),
                ext: handle.clone(),
            })
            .into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "controls", "layout_tour.controls", "root", "children");
        ext.place(cx, "a", "layout_tour.card", "root", "children");
        ext.place(cx, "right", "yard.column", "root", "children");
        ext.place(cx, "b", "layout_tour.card", "right", "children");
        ext.place(cx, "c", "layout_tour.card", "right", "children");
        cx.open_window(gpui::WindowOptions::default(), shell::new_shell)
    });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    app.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    app.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    app.simulate_window_resize(window.into(), gpui::size(gpui::px(1200.), gpui::px(600.)));
    let draw = |app: &mut gpui::TestAppContext| {
        gpui::AnyWindowHandle::from(window)
            .update(app, |_, window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            })
            .unwrap();
    };
    draw(&mut app);
    let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
    let click = |visual: &mut gpui::VisualTestContext, selector| {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        visual.simulate_click(bounds.center(), Default::default());
    };

    assert!(visual.debug_bounds("COUNT-d").is_none());
    click(&mut visual, "BUTTON-add d");
    draw(&mut app);
    assert!(visual.debug_bounds("COUNT-d").is_some());
    assert_eq!(
        card_windows.borrow()["d"],
        gpui::AnyWindowHandle::from(window)
    );
    let d_first = cards.borrow()["d"].upgrade().unwrap();

    // Clicking `add d` again is refused and keeps the original `d`.
    click(&mut visual, "BUTTON-add d");
    draw(&mut app);
    assert_eq!(cards.borrow()["d"].upgrade().unwrap(), d_first);

    // Count `b` twice, then move `b` to `root` at the end.
    for _ in 0..2 {
        click(&mut visual, "COUNT-b");
        draw(&mut app);
    }
    click(&mut visual, "BUTTON-move b to root");
    draw(&mut app);
    let b = cards.borrow()["b"].upgrade().unwrap();
    assert_eq!(app.update(|cx| b.read(cx).count), 2);
    assert!(
        visual.debug_bounds("COUNT-b").unwrap().origin.x
            > visual.debug_bounds("COUNT-d").unwrap().origin.x
    );

    // Remove `a`: it disappears and its entity is dropped.
    click(&mut visual, "BUTTON-remove a");
    draw(&mut app);
    assert!(visual.debug_bounds("COUNT-a").is_none());
    assert!(cards.borrow()["a"].upgrade().is_none());

    // Refused buttons leave the shown layout unchanged.
    for selector in [
        "BUTTON-move right into c",
        "BUTTON-move c to b.side",
        "BUTTON-remove root",
    ] {
        click(&mut visual, selector);
        draw(&mut app);
        for present in ["COUNT-b", "COUNT-c", "COUNT-d"] {
            assert!(visual.debug_bounds(present).is_some(), "{selector}");
        }
    }
}
