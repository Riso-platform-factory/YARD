mod workbench_support;

use gpui::{Pixels, TestAppContext, VisualTestContext, point, px};
use serde_json::json;
use workbench_support::*;
use yard_shell::{is_hidden, node_bounds, window_user_layer_len};

fn length(visual: &mut VisualTestContext, part: &str) -> Pixels {
    let bounds = bounds(visual, part);
    if part == PANEL {
        bounds.size.height
    } else {
        bounds.size.width
    }
}

fn near(actual: Pixels, expected: Pixels, part: &str) {
    assert!(
        (f32::from(actual) - f32::from(expected)).abs() <= 2.,
        "{part}: {actual:?}, expected {expected:?}"
    );
}

#[gpui::test]
fn sizes_scale_with_the_ui_font_and_drag_clamps_at_each_minimum(cx: &mut TestAppContext) {
    let app = large_app(cx, populated);
    let mut visual = app.visual(cx);
    for action in ["yard::TogglePanel", "yard::ToggleSecondarySideBar"] {
        dispatch(&mut visual, action);
    }
    for font in [16., 20.] {
        app.write_settings(cx, json!({"theme":{"ui_font_size":font}}));
        app.draw(cx);
        for (part, rems) in [(PRIMARY, 16.), (SECONDARY, 16.), (PANEL, 12.)] {
            near(length(&mut visual, part), px(rems * font), part);
        }
        let rem = px(font);
        for (part, delta, min) in [(PRIMARY, -9., 10.), (SECONDARY, 9., 10.), (PANEL, 8., 6.)] {
            let from = sash(&mut visual, part);
            let to = if part == PANEL {
                point(from.x, from.y + rem * delta)
            } else {
                point(from.x + rem * delta, from.y)
            };
            drag(&mut visual, from, to);
            app.draw(cx);
            near(length(&mut visual, part), rem * min, part);
            visual.update(|_, cx| assert!(!is_hidden(cx, part), "{part}"));
            let handle = sash(&mut visual, part);
            double_click(&mut visual, handle);
            app.draw(cx);
        }
    }

    visual.update(|_, cx| assert!(node_bounds(cx, ACTIVITY).is_none()));
}

#[gpui::test]
fn remembered_workbench_sizes_rescale_while_application_split_sizes_stay_in_pixels(
    cx: &mut TestAppContext,
) {
    let app = large_app(cx, populated);
    let mut visual = app.visual(cx);
    app.write_settings(cx, json!({"theme":{"ui_font_size":16}}));
    visual.update(|_, cx| {
        let extension = cx.global::<Probe>().0.clone();
        extension.set_props(cx, "app-root", json!({"sizes":{"document":240}}));
    });
    dispatch(&mut visual, "yard::TogglePanel");
    app.draw(cx);

    for (part, delta) in [(PRIMARY, 48.), (PANEL, -48.)] {
        let from = sash(&mut visual, part);
        let to = if part == PANEL {
            point(from.x, from.y + px(delta))
        } else {
            point(from.x + px(delta), from.y)
        };
        drag(&mut visual, from, to);
        app.draw(cx);
    }
    for font in [16., 20.] {
        app.write_settings(cx, json!({"theme":{"ui_font_size":font}}));
        app.draw(cx);
        visual.update(|_, cx| {
            assert_eq!(node(cx, FRAME).props["sizes"][PRIMARY], 19.);
            assert_eq!(node(cx, CENTER).props["sizes"][PANEL], 15.);
            assert_eq!(node(cx, "app-root").props["sizes"]["document"], 240);
        });
        near(length(&mut visual, PRIMARY), px(19. * font), PRIMARY);
        near(length(&mut visual, PANEL), px(15. * font), PANEL);
        near(length(&mut visual, "document"), px(240.), "document");
    }
}

#[gpui::test]
fn sash_drag_is_saved_and_only_its_part_resets_even_after_a_narrow_window(cx: &mut TestAppContext) {
    let app = large_app(cx, populated);
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::ToggleSecondarySideBar");
    dispatch(&mut visual, "yard::TogglePanel");
    app.draw(cx);
    let font = cx.read(yard_ui::ui_font_size);
    for (part, delta) in [(PRIMARY, 45.), (SECONDARY, -60.), (PANEL, -58.)] {
        let from = sash(&mut visual, part);
        let to = if part == PANEL {
            point(from.x, from.y + px(delta))
        } else {
            point(from.x + px(delta), from.y)
        };
        drag(&mut visual, from, to);
        app.draw(cx);
    }
    let initial = [PRIMARY, SECONDARY, PANEL].map(|part| length(&mut visual, part));
    assert!(initial[0] > font * 16.);
    assert!(initial[1] > font * 16.);
    assert!(initial[2] > font * 12.);
    let layout_file = app.paths().layout_file();
    let saved = std::fs::read(&layout_file).expect("drag writes the layout user layer");
    let saved_ops: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    for split in [FRAME, CENTER] {
        assert!(
            saved_ops["operations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["op"] == "props" && op["node"] == split),
            "{saved_ops}"
        );
    }
    let snapshot =
        visual.update(|window, cx| (yard_shell::inspect(cx), window_user_layer_len(window, cx)));

    resize(
        app.window().into(),
        cx,
        f32::from(font) * 34.,
        f32::from(font) * 18.,
    );
    for (i, part, min) in [(0, PRIMARY, 10.), (1, SECONDARY, 10.), (2, PANEL, 6.)] {
        let drawn = length(&mut visual, part);
        assert!(drawn < initial[i], "{part} shrinks");
        assert!(drawn >= font * min - px(2.), "{part} keeps its minimum");
    }
    let editor = bounds(&mut visual, EDITOR);
    assert!(editor.size.width >= font * 5. - px(2.));
    assert!(editor.size.height >= font * 6.25 - px(2.));
    visual.update(|window, cx| {
        assert_eq!(
            (yard_shell::inspect(cx), window_user_layer_len(window, cx)),
            snapshot
        )
    });
    assert_eq!(std::fs::read(layout_file).unwrap(), saved);
    resize(app.window().into(), cx, 1200., 900.);
    for (part, expected) in [PRIMARY, SECONDARY, PANEL].into_iter().zip(initial) {
        near(length(&mut visual, part), expected, part);
    }

    let at = sash(&mut visual, PRIMARY);
    double_click(&mut visual, at);
    app.draw(cx);
    near(length(&mut visual, PRIMARY), font * 16., PRIMARY);
    near(length(&mut visual, SECONDARY), initial[1], SECONDARY);
    near(length(&mut visual, PANEL), initial[2], PANEL);
    visual.update(|_, cx| {
        let current = yard_shell::inspect(cx);
        assert_eq!(snapshot.0.len(), current.len());
        for (old, new) in snapshot.0.iter().zip(&current) {
            let (mut old, mut new) = (old.clone(), new.clone());
            if old.id == FRAME {
                for node in [&mut old, &mut new] {
                    if let Some(sizes) = node
                        .props
                        .get_mut("sizes")
                        .and_then(|value| value.as_object_mut())
                    {
                        sizes.remove(PRIMARY);
                    }
                }
            }
            assert_eq!(old, new, "reset changed unrelated properties of {}", old.id);
        }
    });

    let at = sash(&mut visual, PANEL);
    double_click(&mut visual, at);
    app.draw(cx);
    near(length(&mut visual, PRIMARY), font * 16., PRIMARY);
    near(length(&mut visual, SECONDARY), initial[1], SECONDARY);
    near(length(&mut visual, PANEL), font * 12., PANEL);
}

#[gpui::test]
fn snapping_a_side_bar_or_panel_hides_it_and_leaves_no_reopen_handle(cx: &mut TestAppContext) {
    let app = large_app(cx, populated);
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::TogglePanel");
    app.draw(cx);
    for (part, toggle) in [
        (PRIMARY, "yard::TogglePrimarySideBar"),
        (PANEL, "yard::TogglePanel"),
        (SECONDARY, "yard::ToggleSecondarySideBar"),
    ] {
        if part == SECONDARY {
            dispatch(&mut visual, toggle);
            app.draw(cx);
        }
        let old = bounds(&mut visual, part);
        let from = sash(&mut visual, part);
        let to = if part == PANEL {
            point(from.x, old.bottom() - px(8.))
        } else if part == SECONDARY {
            point(old.right() - px(8.), from.y)
        } else {
            point(old.left() + px(8.), from.y)
        };
        drag(&mut visual, from, to);
        app.draw(cx);
        let after_snap = visual.update(|window, cx| {
            assert!(is_hidden(cx, part), "{part}");
            assert!(node_bounds(cx, part).is_none(), "{part}");
            window_user_layer_len(window, cx)
        });

        let editor = bounds(&mut visual, EDITOR);
        let hidden_line = if part == PANEL {
            point(editor.center().x, editor.bottom() - px(1.))
        } else if part == SECONDARY {
            point(editor.right() - px(1.), editor.center().y)
        } else {
            point(editor.left(), editor.center().y)
        };
        drag(&mut visual, hidden_line, from);
        app.draw(cx);
        visual.update(|window, cx| {
            assert!(is_hidden(cx, part), "no sash drags {part} back out");
            assert_eq!(window_user_layer_len(window, cx), after_snap);
        });
        dispatch(&mut visual, toggle);
        app.draw(cx);
        assert!(length(&mut visual, part) > px(0.));
    }
}

#[gpui::test]
fn toggling_a_part_mid_drag_cancels_the_resize_and_saves_only_visibility(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for (part, action) in [
        (SECONDARY, "yard::ToggleSecondarySideBar"),
        (PANEL, "yard::TogglePanel"),
    ] {
        for (op, shown) in [("show", true), ("hide", false)] {
            let mut context = cx.new_app();
            let app = large_app(&mut context, populated);
            let mut visual = app.visual(&context);
            if !shown {
                dispatch(&mut visual, action);
                app.draw(&mut context);
            }
            let from = sash(&mut visual, PRIMARY);
            drag(&mut visual, from, point(from.x + px(48.), from.y));
            app.draw(&mut context);
            let width = length(&mut visual, PRIMARY);
            let file = app.paths().layout_file();
            let initial: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            let mut expected = initial["operations"].as_array().unwrap().clone();
            expected.push(json!({"op":op, "node":part}));

            let from = sash(&mut visual, PRIMARY);
            let to = point(from.x + px(75.), from.y);
            visual.simulate_mouse_move(from, None, Default::default());
            visual.simulate_mouse_down(from, gpui::MouseButton::Left, Default::default());
            // Flush the deferred action without drawing, then deliver motion and release
            // to the input handlers installed by the previous frame.
            dispatch(&mut visual, action);
            visual.update(|window, cx| {
                assert_eq!(is_hidden(cx, part), !shown, "toggle runs before release");
                window.dispatch_event(
                    gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position: to,
                        pressed_button: Some(gpui::MouseButton::Left),
                        modifiers: Default::default(),
                    }),
                    cx,
                );
                window.dispatch_event(
                    gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                        position: to,
                        button: gpui::MouseButton::Left,
                        click_count: 1,
                        modifiers: Default::default(),
                    }),
                    cx,
                );
            });
            app.draw(&mut context);

            visual.update(|_, cx| {
                assert_eq!(node_bounds(cx, part).is_some(), shown, "{op} {part}");
                assert_eq!(is_hidden(cx, part), !shown, "{op} {part}");
            });
            let after = length(&mut visual, PRIMARY);
            let saved: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            if after != width || saved["operations"].as_array().unwrap() != &expected {
                failures.push((part, op, width, after, saved));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "toggles did not cancel the resize: {failures:?}"
    );
}

#[gpui::test]
fn right_and_middle_button_sash_gestures_leave_a_remembered_size_unchanged(
    cx: &mut TestAppContext,
) {
    let mut failures = Vec::new();
    for button in [gpui::MouseButton::Right, gpui::MouseButton::Middle] {
        for click_count in [1, 2] {
            let mut context = cx.new_app();
            let app = large_app(&mut context, populated);
            let mut visual = app.visual(&context);
            let default_width = length(&mut visual, PRIMARY);
            let from = sash(&mut visual, PRIMARY);
            drag(&mut visual, from, point(from.x + px(48.), from.y));
            app.draw(&mut context);
            let width = length(&mut visual, PRIMARY);
            assert!(width > default_width);
            let file = app.paths().layout_file();
            let saved = std::fs::read(&file).unwrap();

            let position = sash(&mut visual, PRIMARY);
            visual.simulate_mouse_move(position, None, Default::default());
            visual.simulate_event(gpui::MouseDownEvent {
                position,
                button,
                click_count,
                modifiers: Default::default(),
                first_mouse: false,
            });
            let release = if click_count == 1 {
                let to = point(position.x + px(60.), position.y);
                visual.simulate_mouse_move(to, button, Default::default());
                to
            } else {
                position
            };
            visual.simulate_event(gpui::MouseUpEvent {
                position: release,
                button,
                click_count,
                modifiers: Default::default(),
            });
            app.draw(&mut context);
            let actual = length(&mut visual, PRIMARY);
            if actual != width || std::fs::read(&file).unwrap() != saved {
                failures.push((button, click_count, width, actual));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "non-primary gestures altered the remembered size: {failures:?}"
    );
}
