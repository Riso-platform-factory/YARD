#[allow(dead_code)]
#[path = "../../yard_ui/tests/support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use futures::FutureExt as _;
use gpui::{AnyWindowHandle, App, TestAppContext, VisualTestContext, px, size};
use std::{cell::RefCell, rc::Rc};
use support::{Fixture, application};
use yard_shell::{Extension, WindowOpenError, WindowOptions};

fn observe_titles(cx: &mut App) -> Rc<RefCell<Vec<Option<String>>>> {
    let titles = Rc::new(RefCell::new(Vec::new()));
    let observed = titles.clone();
    yard_app::observe_window_creation(cx, move |options| {
        observed.borrow_mut().push(
            options
                .titlebar
                .as_ref()
                .and_then(|bar| bar.title.as_ref())
                .map(ToString::to_string),
        );
    });
    titles
}

fn request_window(
    cx: &TestAppContext,
    extension: &Extension,
    options: WindowOptions,
) -> Result<AnyWindowHandle, WindowOpenError> {
    let pending = cx.update(|cx| extension.open_window(cx, options))?;
    cx.run_until_parked();
    pending.now_or_never().expect("opening completed")
}

fn assert_title(cx: &TestAppContext, window: AnyWindowHandle, expected: &str) {
    let mut visual = VisualTestContext::from_window(window, cx);
    assert_eq!(visual.window_title().as_deref(), Some(expected));
    visual.simulate_accessibility_activation();
    visual.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
    assert!(
        visual.debug_bounds("page-tabs").is_none(),
        "no tab strip with no page open"
    );
    assert!(
        visual.debug_bounds("window-title").is_some(),
        "window title label drawn in the title bar"
    );
    let frames = a11y::draw_active_tree(&mut visual);
    let nodes = &frames.nodes;
    assert!(
        nodes
            .iter()
            .any(|(_, node)| node.role() == gpui::Role::Label && node.label() == Some(expected)),
        "window title label {expected:?}"
    );
    assert!(
        !nodes.iter().any(|(_, node)| node.role() == gpui::Role::Tab),
        "no root tab when no page is open"
    );
}

#[gpui::test]
fn the_options_opener_applies_a_title_to_the_new_window(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let cx = cx.new_app();
    let mut app = application();
    app.product.name = "Notes";
    let (extension, observed) = cx.update(|cx| {
        let extension = fixture.init(cx, app);
        let observed = observe_titles(cx);
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        (extension, observed)
    });
    cx.run_until_parked();
    let initial = cx.windows()[0];
    assert_eq!(observed.borrow_mut().pop(), Some(Some("Notes".into())));
    assert!(observed.borrow().is_empty());
    assert_title(&cx, initial, "Notes");
    cx.update(|cx| yard_shell::set_window_title(cx, "Projects"));

    let mut opened_windows = Vec::new();
    for (title, expected) in [
        (Some("Draft"), "Draft"),
        (Some(""), "Projects"),
        (Some(" \t "), "Projects"),
        (None, "Projects"),
    ] {
        let opened = request_window(
            &cx,
            &extension,
            WindowOptions {
                title: title.map(Into::into),
                ..WindowOptions::default()
            },
        )
        .unwrap();
        assert_ne!(opened, initial);
        assert_eq!(observed.borrow_mut().pop(), Some(Some(expected.into())));
        assert!(observed.borrow().is_empty(), "exactly one creation attempt");
        assert_title(&cx, opened, expected);
        assert_title(&cx, initial, "Projects");
        opened_windows.push(opened);
    }

    cx.update(|cx| yard_shell::set_window_title(cx, "Calendar"));
    cx.run_until_parked();
    assert_title(&cx, opened_windows[0], "Draft");
    for window in [
        initial,
        opened_windows[1],
        opened_windows[2],
        opened_windows[3],
    ] {
        assert_title(&cx, window, "Calendar");
    }
}

#[gpui::test]
fn rejected_and_refused_opens_leave_the_next_window_title_unchanged(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let cx = cx.new_app();
    let mut app = application();
    app.product.name = "Notes";
    let extension = cx.update(|cx| {
        let extension = fixture.init(cx, app);
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        extension
    });
    cx.run_until_parked();
    let observed = cx.update(observe_titles);
    let initial = cx.windows()[0];

    for invalid_title in ["Private\0suffix", "\0"] {
        let Err(error) = cx.update(|cx| {
            extension.open_window(
                cx,
                WindowOptions {
                    title: Some(invalid_title.into()),
                    ..WindowOptions::default()
                },
            )
        }) else {
            panic!("NUL title is refused immediately");
        };
        assert_eq!(error, WindowOpenError::InvalidTitle);
        assert!(!error.to_string().contains("Private"));
    }
    assert_eq!(
        request_window(
            &cx,
            &extension,
            WindowOptions {
                initial_size: Some(size(px(0.), px(400.))),
                title: Some("Invalid size title".into()),
                ..WindowOptions::default()
            },
        ),
        Err(WindowOpenError::InvalidSize {
            field: "window initial size"
        })
    );
    assert!(
        observed.borrow().is_empty(),
        "GPUI received invalid options"
    );
    assert_eq!(cx.windows(), [initial]);

    cx.update(yard_app::refuse_window_creation);
    assert_eq!(
        request_window(
            &cx,
            &extension,
            WindowOptions {
                title: Some("Refused title".into()),
                ..WindowOptions::default()
            },
        ),
        Err(WindowOpenError::Platform)
    );
    assert_eq!(cx.windows(), [initial]);

    let sibling = request_window(&cx, &extension, WindowOptions::default()).unwrap();
    assert_eq!(
        *observed.borrow(),
        [Some("Refused title".into()), Some("Notes".into())]
    );
    assert_title(&cx, sibling, "Notes");
    assert_title(&cx, initial, "Notes");
}

#[gpui::test]
fn kept_and_disk_restores_do_not_reuse_the_windows_own_title(root: &mut TestAppContext) {
    let fixture = Fixture::new();
    let cx = root.new_app();
    let mut app = application();
    app.product.name = "Notes";
    let (extension, initial_observed) = cx.update(|cx| {
        let extension = fixture.init(cx, app);
        yard_shell::set_last_window_policy(cx, yard_shell::LastWindowPolicy::KeepAlive);
        let observed = observe_titles(cx);
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        (extension, observed)
    });
    cx.run_until_parked();
    let initial = cx.windows()[0];
    assert_eq!(
        initial_observed.borrow_mut().pop(),
        Some(Some("Notes".into()))
    );

    cx.update(|cx| yard_shell::set_window_title(cx, "Workspace"));
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(initial, &cx);
    visual.update(|window, cx| extension.set_window_title(window, "Private draft", cx));
    assert_title(&cx, initial, "Private draft");
    assert!(!visual.simulate_close());
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    cx.update(|cx| {
        assert!(yard_shell::kept_session_window(cx).is_some());
        yard_shell::reopen(cx);
    });
    cx.run_until_parked();
    let [reopened] = cx.windows().try_into().expect("one kept window reopened");
    assert_eq!(*initial_observed.borrow(), [Some("Workspace".into())]);
    assert_title(&cx, reopened, "Workspace");

    let mut visual = VisualTestContext::from_window(reopened, &cx);
    visual.update(|window, cx| extension.set_window_title(window, "Private draft", cx));
    assert_title(&cx, reopened, "Private draft");
    cx.quit();
    cx.run_until_parked();
    let session_file = fixture.paths.session_file();
    assert!(session_file.is_file(), "quit completed the session save");

    let restored = root.new_app();
    let (extension, observed) = restored.update(|cx| {
        let extension = fixture.init(cx, app);
        yard_shell::set_last_window_policy(cx, yard_shell::LastWindowPolicy::KeepAlive);
        let observed = observe_titles(cx);
        assert!(yard_shell::saved_session(cx, &session_file).is_some());
        yard_app::open_initial_windows(cx, app, &fixture.paths);
        (extension, observed)
    });
    restored.run_until_parked();
    let [restored_window] = restored
        .windows()
        .try_into()
        .expect("one disk window restored");
    assert_eq!(*observed.borrow(), [Some("Notes".into())]);
    assert_title(&restored, restored_window, "Notes");
    restored.update(|cx| yard_shell::set_window_title(cx, "Archive"));
    restored.run_until_parked();
    assert_title(&restored, restored_window, "Archive");

    assert!(!VisualTestContext::from_window(restored_window, &restored).simulate_close());
    restored.run_until_parked();
    assert!(restored.windows().is_empty());
    let own = request_window(
        &restored,
        &extension,
        WindowOptions {
            title: Some("New draft".into()),
            ..WindowOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        *observed.borrow(),
        [Some("Notes".into()), Some("New draft".into())]
    );
    assert_title(&restored, own, "New draft");
}
