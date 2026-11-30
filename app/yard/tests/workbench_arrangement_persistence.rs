mod workbench_support;

use gpui::{TestAppContext, VisualTestContext, px};
use serde_json::json;
use std::{cell::RefCell, fs, time::Duration};
use workbench_support::*;
use yard_app::{Application, Arrangement, BarSpan, Span::Inset};
use yard_shell::{AutostartBackend, Extension, SecretStore, TrayBackend, inspect, shown_layout};
use yard_test::TestApp;

const REVIEW: &str = "probe.arrangement-review";

fn contributions(cx: &mut gpui::App, ext: &Extension) {
    with_bars(cx, ext);
    ext.named_layout(cx, REVIEW, |layout| {
        layout.add("review-output", "probe.card", PANEL, "children");
        layout.set_hidden("output", true);
    });
}

fn restart(cx: &mut TestAppContext, home: &TestApp, application: Application, session: bool) {
    cx.update(|cx| {
        yard_app::init_with_backends(
            cx,
            application,
            home.paths(),
            &[("probe", contributions)],
            |_, _| Vec::new(),
            &RefCell::new(yard_app::OpenUrls::default()),
            yard_app::Backends {
                secret_store: Some(SecretStore::memory()),
                tray_backend: Some(TrayBackend::memory()),
                autostart_backend: Some(AutostartBackend::memory()),
            },
        );
        if session {
            yard_app::open_initial_windows(cx, application, home.paths());
        } else {
            yard_app::open_window(cx, application, None, None);
        }
    });
    cx.run_until_parked();
}

fn display_uuid(cx: &TestAppContext) -> String {
    cx.read(|cx| cx.displays()[0].uuid().unwrap().to_string())
}

#[gpui::test]
fn saved_layers_restore_identically_under_both_arrangements(cx: &mut TestAppContext) {
    let home = TestApp::builder().boot(cx);
    let paths = home.paths();
    let files = [
        paths.layout_file(),
        paths.named_layout_file(REVIEW),
        paths.session_file(),
    ];
    let default_layer = json!([
        {"op":"props", "node":FRAME, "props":{"sizes":{(PRIMARY):19}}},
        {"op":"props", "node":CENTER, "props":{"sizes":{(PANEL):13}}},
        {"op":"show", "node":PANEL},
        {"op":"hide", "node":"other-document"}
    ]);
    let named_layer = json!([
        {"op":"props", "node":FRAME, "props":{"sizes":{(PRIMARY):21}}},
        {"op":"props", "node":CENTER, "props":{"sizes":{(PANEL):14}}},
        {"op":"show", "node":PANEL},
        {"op":"hide", "node":"document"}
    ]);
    let session_layer = json!([
        {"op":"props", "node":FRAME, "props":{"sizes":{(PRIMARY):23, (SECONDARY):14}}},
        {"op":"props", "node":CENTER, "props":{"sizes":{(PANEL):15}}},
        {"op":"show", "node":PANEL},
        {"op":"show", "node":SECONDARY},
        {"op":"hide", "node":"other-document"}
    ]);
    let mut saved = [
        json!({"version":1, "operations":default_layer}),
        json!({"version":1, "operations":named_layer}),
        json!({"version":1, "windows":[{
            "bounds":{"state":"windowed", "x":0, "y":0, "width":1200, "height":900},
            "display":null, "layout":REVIEW,
            "layers":{(REVIEW):session_layer}
        }]}),
    ]
    .map(|value| serde_json::to_vec_pretty(&value).unwrap());
    for (file, bytes) in files.iter().zip(&saved) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }

    // Seed the comparison with bytes from the normal session writer, which
    // records the test display and schedules a save even on startup.
    let original_display = {
        let mut context = cx.new_app();
        restart(&mut context, &home, yard::startup::application(), true);
        let window = first_window(&context).into();
        resize(window, &mut context, 1200., 900.);
        context.executor().advance_clock(Duration::from_secs(1));
        context.run_until_parked();
        saved[2] = fs::read(&files[2]).unwrap();
        display_uuid(&context)
    };

    for session in [false, true] {
        let mut states = Vec::new();
        for (inset, arrangement) in [
            (false, Arrangement::default()),
            (
                true,
                Arrangement::default().status_bar(BarSpan::both(Inset)),
            ),
        ] {
            let mut context = cx.new_app();
            let mut expected_files = saved.clone();
            if session {
                // Each GPUI test context creates a display with a new UUID.
                // Keep the saved window on the same simulated display at restart.
                let session_bytes = std::str::from_utf8(&saved[2]).unwrap();
                assert!(session_bytes.contains(&original_display));
                expected_files[2] = session_bytes
                    .replace(&original_display, &display_uuid(&context))
                    .into_bytes();
                fs::write(&files[2], &expected_files[2]).unwrap();
            }
            restart(
                &mut context,
                &home,
                yard::startup::application().workbench_with(arrangement),
                session,
            );
            let window = first_window(&context).into();
            resize(window, &mut context, 1200., 900.);
            let mut visual = VisualTestContext::from_window(window, &context);
            let mut restored = Vec::new();
            let font = context.read(yard_ui::ui_font_size);
            let cases: &[(&str, f32, f32, &str)] = if session {
                &[(REVIEW, 23., 15., "other-document")]
            } else {
                &[
                    ("yard.default", 19., 13., "other-document"),
                    (REVIEW, 21., 14., "document"),
                ]
            };
            for &(layout, primary_rem, panel_rem, hidden_document) in cases {
                visual.update(|window, cx| {
                    if !session && layout == REVIEW {
                        cx.global::<Probe>()
                            .0
                            .clone()
                            .show_layout(window, cx, layout);
                    }
                    assert_eq!(shown_layout(cx, window), layout);
                    assert!(node(cx, hidden_document).hidden);
                    let visible_document = if hidden_document == "document" {
                        "other-document"
                    } else {
                        "document"
                    };
                    assert!(!node(cx, visible_document).hidden);
                    assert!(!node(cx, PANEL).hidden);
                    assert_eq!(node(cx, SECONDARY).hidden, !session);
                    assert_eq!(node(cx, "app-root").depth, node(cx, EDITOR).depth + 1);
                    assert_eq!(node(cx, "files").depth, node(cx, PRIMARY).depth + 1);
                    if layout == REVIEW {
                        assert_eq!(node(cx, "review-output").depth, node(cx, PANEL).depth + 1);
                        assert!(node(cx, "output").hidden);
                    }
                    restored.push(inspect(cx));
                });
                draw(window, &mut context);
                let primary = bounds(&mut visual, PRIMARY);
                let status = bounds(&mut visual, STATUS);
                assert_eq!(primary.size.width, font * primary_rem);
                assert_eq!(bounds(&mut visual, PANEL).size.height, font * panel_rem);
                assert_eq!(status.left(), if inset { primary.right() } else { px(0.) });
                let right = if session {
                    let secondary = bounds(&mut visual, SECONDARY);
                    assert_eq!(secondary.size.width, font * 14.);
                    if inset { secondary.left() } else { px(1200.) }
                } else {
                    px(1200.)
                };
                assert_eq!(status.right(), right);
                for item in ["title-item", "status-left", "status-right"] {
                    assert!(
                        visual.update(|_, cx| yard_shell::node_bounds(cx, item).is_some()),
                        "{item}"
                    );
                }
            }
            context.executor().advance_clock(Duration::from_secs(1));
            context.run_until_parked();
            for (file, expected) in files.iter().zip(&expected_files) {
                let actual = fs::read(file).unwrap();
                assert!(
                    actual == *expected,
                    "restore rewrote {}\nexpected:\n{}\nactual:\n{}",
                    file.display(),
                    String::from_utf8_lossy(expected),
                    String::from_utf8_lossy(&actual)
                );
            }
            states.push(restored);
        }
        assert_eq!(states[0], states[1], "session={session}");
    }
}
