#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use futures::FutureExt as _;
use gpui::{Pixels, Size, TestAppContext, WindowBounds};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};
use support::{Fixture, application, bounds, dimensions, rect, save_window, saved_rect};
use tracing::Level;
use yard_app::{WindowDefaults, open_window};
use yard_log_capture::TraceLine;
use yard_shell::{WindowOpenError, WindowOptions};

yard_log_capture::install_before_main!();

const PRIVATE_TITLE: &str = "/private/size-probe/customer-window";

fn assert_size(line: &TraceLine, source: &str, expected: Size<Pixels>) {
    assert_eq!(line.fields["source"].trim_matches('"'), source, "{line:?}");
    for (field, expected) in [("width", expected.width), ("height", expected.height)] {
        let actual: f32 = line.fields[field]
            .trim_matches('"')
            .trim_end_matches("px")
            .parse()
            .unwrap();
        assert_eq!(actual, f32::from(expected), "{line:?}");
    }
    assert!(!line.fields.contains_key("title"), "{line:?}");
}

#[gpui::test(iterations = 20)]
fn window_open_records_size_sources_and_warns_when_the_effective_minimum_is_capped(
    root: &mut TestAppContext,
) {
    let fixture = Fixture::new();
    let app_only_fixture = Fixture::new();
    let mut cx = root.new_app();
    let app_only = root.new_app();
    let mut baseline = root.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(740., 490.)),
        min_size: None,
    });
    app_only.update(|cx| {
        app_only_fixture.init(cx, app);
    });
    baseline.update(yard_ui::init);
    let minima = Rc::new(RefCell::new(Vec::new()));
    let (extension, visible, file) = cx.update(|cx| {
        let extension = fixture.init(cx, app);
        let observed = minima.clone();
        yard_app::observe_window_creation(cx, move |options: &gpui::WindowOptions| {
            observed.borrow_mut().push(options.window_min_size);
        });
        let display = cx.primary_display().unwrap();
        let file = fixture.paths.window_file();
        save_window(
            &file,
            &display.uuid().unwrap().to_string(),
            saved_rect(100., 120., 820., 620.),
        );
        (extension, display.visible_bounds(), file)
    });

    yard_log_capture::capture_logs(|trace| {
        let explicit_task = cx.update(|cx| {
            open_window(
                cx,
                app,
                Some(file.clone()),
                Some(WindowBounds::Windowed(rect(40., 60., 900., 700.))),
            )
        });
        cx.run_until_parked();
        let _ = explicit_task.now_or_never().expect("window open completed");

        let saved_task = cx.update(|cx| open_window(cx, app, Some(file), None));
        cx.run_until_parked();
        let saved_window = saved_task.now_or_never().expect("window open completed");

        cx.update(|cx| {
            saved_window
                .update(cx, |_, window, _| window.activate_window())
                .unwrap();
        });
        cx.simulate_window_resize(saved_window, dimensions(960., 640.));
        cx.run_until_parked();
        let active_task = cx.update(|cx| open_window(cx, app, None, None));
        cx.run_until_parked();
        let _ = active_task.now_or_never().expect("window open completed");

        for (initial_size, min_size, expected_size) in [
            (
                dimensions(640., 480.),
                Some(dimensions(5000., 360.)),
                Size::new(visible.size.width, gpui::px(480.)),
            ),
            (
                dimensions(640., 480.),
                Some(dimensions(420., 4000.)),
                Size::new(gpui::px(640.), visible.size.height),
            ),
            (dimensions(5000., 4000.), None, visible.size),
        ] {
            let pending = cx.update(|cx| {
                extension
                    .open_window(
                        cx,
                        WindowOptions {
                            initial_size: Some(initial_size),
                            min_size,
                            title: Some(PRIVATE_TITLE.into()),
                            always_on_top: None,
                        },
                    )
                    .unwrap()
            });
            cx.run_until_parked();
            let window = pending.now_or_never().expect("opening completed").unwrap();
            assert_eq!(bounds(&mut cx, window).size, expected_size);
        }

        let app_task = app_only.update(|cx| open_window(cx, app, None, None));
        app_only.run_until_parked();
        let _ = app_task.now_or_never().expect("window open completed");

        let pending = baseline.update(|cx| open_window(cx, application(), None, None));
        baseline.run_until_parked();
        let window = pending.now_or_never().expect("window open completed");
        let fallback_size = bounds(&mut baseline, window).size;

        assert_eq!(
            *minima.borrow(),
            [
                None,
                None,
                None,
                Some(Size::new(visible.size.width, gpui::px(360.))),
                Some(Size::new(gpui::px(420.), visible.size.height)),
                None,
            ]
        );
        let expected = [
            ("explicit", dimensions(900., 700.)),
            ("saved", dimensions(820., 620.)),
            ("active", dimensions(960., 640.)),
            ("window", Size::new(visible.size.width, gpui::px(480.))),
            ("window", Size::new(gpui::px(640.), visible.size.height)),
            ("window", visible.size),
            ("application", dimensions(740., 490.)),
            ("default", fallback_size),
        ];
        let groups = trace.groups();
        let lines = trace.lines();
        let opens: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "window-open")
            .collect();
        assert_eq!(opens.len(), expected.len(), "{opens:?}");
        for (group, (source, size)) in opens.iter().zip(expected) {
            assert_eq!(group.level, Level::INFO);
            assert!(!group.fields.contains_key("title"), "{group:?}");
            let size_lines: Vec<_> = lines
                .iter()
                .filter(|line| {
                    line.group == Some(group.id)
                        && line.level == Level::DEBUG
                        && line.fields.contains_key("source")
                        && line.fields.contains_key("width")
                        && line.fields.contains_key("height")
                })
                .collect();
            assert_eq!(size_lines.len(), 1, "{size_lines:?}");
            assert_size(size_lines[0], source, size);
        }
        for (group, expected) in opens[3..6].iter().zip([
            &[
                "fit-visible-area-and-minimum",
                "minimum-exceeds-visible-area",
            ][..],
            &[
                "fit-visible-area-and-minimum",
                "minimum-exceeds-visible-area",
            ][..],
            &["fit-visible-area-and-minimum"][..],
        ]) {
            let reasons: BTreeSet<_> = lines
                .iter()
                .filter(|line| line.group == Some(group.id) && line.level == Level::WARN)
                .map(|line| line.fields["reason"].trim_matches('"'))
                .collect();
            assert_eq!(reasons, expected.iter().copied().collect::<BTreeSet<_>>());
        }
        let restore_parents: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "window-bounds-restore")
            .map(|group| group.parent.expect("restore runs inside window-open"))
            .collect();
        assert_eq!(
            restore_parents,
            opens[..2].iter().map(|group| group.id).collect::<Vec<_>>(),
        );
        trace.assert_absent(&[PRIVATE_TITLE], "private window title leaked");
    });
}

#[gpui::test(iterations = 20)]
fn invalid_configured_startup_size_warns_and_opens_with_gpui_defaults(root: &mut TestAppContext) {
    let fixture = Fixture::new();
    let mut cx = root.new_app();
    let mut raw = root.new_app();
    let app = application().window_defaults(WindowDefaults {
        initial_size: Some(dimensions(0., 600.)),
        min_size: Some(dimensions(1000., 800.)),
    });
    cx.update(|cx| fixture.init(cx, app));
    let minima = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let minima = minima.clone();
        yard_app::observe_window_creation(cx, move |options| {
            minima.borrow_mut().push(options.window_min_size);
        });
    });
    raw.update(yard_ui::init);
    let pending = raw.update(|cx| open_window(cx, application(), None, None));
    raw.run_until_parked();
    let default_window = pending.now_or_never().expect("window open completed");
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| yard_app::open_initial_windows(cx, app, &fixture.paths));
        cx.run_until_parked();
        let windows = cx.windows();
        assert_eq!(windows.len(), 1);
        assert_eq!(
            bounds(&mut cx, windows[0]),
            bounds(&mut raw, default_window)
        );
        assert_eq!(*minima.borrow(), [None]);
        let lines = trace.lines();
        assert!(
            lines.iter().any(|line| {
                line.level == Level::WARN
                    && line
                        .fields
                        .get("reason")
                        .is_some_and(|reason| reason == "invalid-configured-size")
            }),
            "{lines:#?}"
        );
    });
}

#[gpui::test(iterations = 20)]
fn platform_refusal_resolves_the_task_and_is_traced_inside_window_open(root: &mut TestAppContext) {
    let fixture = Fixture::new();
    let cx = root.new_app();
    let extension = cx.update(|cx| {
        let app = application();
        let extension = fixture.init(cx, app);
        yard_app::refuse_window_creation(cx);
        extension
    });
    yard_log_capture::capture_logs(|trace| {
        let pending = cx.update(|cx| {
            extension
                .open_window(
                    cx,
                    WindowOptions {
                        title: Some(PRIVATE_TITLE.into()),
                        ..Default::default()
                    },
                )
                .expect("platform refusal is deferred")
        });
        cx.run_until_parked();
        let result = pending.now_or_never().expect("refusal completed");
        let error = result.expect_err("platform refused the window");
        assert_eq!(error, WindowOpenError::Platform);
        assert_eq!(error.to_string(), "the platform refused to open the window");
        assert!(cx.windows().is_empty());
        let open = trace.group("window-open").expect("window-open group");
        let refusals: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.fields
                    .get("reason")
                    .is_some_and(|reason| reason == "platform-refused")
            })
            .collect();
        assert_eq!(refusals.len(), 1, "{refusals:?}");
        assert_eq!(refusals[0].group, Some(open.id));
        assert_eq!(refusals[0].message, "could not open the requested window");
        assert_eq!(
            refusals[0].fields,
            [("reason".to_owned(), "platform-refused".to_owned())].into()
        );
        trace.assert_absent(&[PRIVATE_TITLE], "private window title leaked");
    });
}
