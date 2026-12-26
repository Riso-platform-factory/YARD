#![cfg(feature = "dev")]

mod tour_cards_support;

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{
    AnyWindowHandle, App, Bounds, OwnedMenuItem, Pixels, Size, TestAppContext, VisualTestContext,
    Window, WindowId, WindowOptions, accesskit::Toggled, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, OnceLock},
};
use tour_cards_support::{
    BootedTour, RenderTrace, TourSpec, contains_rect, lock_tests,
    verify_tour_card_template_with_env,
    window_bars_support::{TextRecorder, bounds, click, dispatch, draw},
};
use yard_shell::{
    AlwaysOnTopBackend, AlwaysOnTopResult, AlwaysOnTopState, AutostartBackend, SecretStore,
    TrayBackend, complete_fullscreen_transition, defer_fullscreen_transitions,
    set_always_on_top_backend, simulate_x11_fullscreen_bounds,
};
use yard_test::{TestApp, Trace, capture_logs_on_all_threads};

const ENV: &str = "WINDOW_OPTIONS_TOUR";
const PREFIX: &str = "window-options-tour";
const TITLE: &str = "Window options";
const NOTES: &str = "Tour: Notes";
const DRAFT: &str = "Tour: Draft";

const SMALL: (&str, &str) = ("window-options-tour-open-small", "Open a small window");
const LARGE: (&str, &str) = ("window-options-tour-open-large", "Open a large window");
const FULLSCREEN: (&str, &str) = ("window-options-tour-fullscreen", "Enter full screen");
const SECOND: (&str, &str) = ("window-options-tour-open-second", "Open a second window");
const TOPMOST: (&str, &str) = ("window-options-tour-toggle-topmost", "Toggle always on top");
const TITLED: (&str, &str) = ("window-options-tour-open-titled", "Open a titled window");
const RENAME: (&str, &str) = ("window-options-tour-rename", "Rename");
const BLANK: (&str, &str) = ("window-options-tour-blank-title", "Blank title");
const RESET: (&str, &str) = ("window-options-tour-reset-title", "Reset");
const CONTROLS: [(&str, &str); 9] = [
    SMALL, LARGE, FULLSCREEN, SECOND, TOPMOST, TITLED, RENAME, BLANK, RESET,
];

fn spec() -> TourSpec {
    static EXTENSIONS: OnceLock<Vec<(&str, yard_app::Init)>> = OnceLock::new();
    let extensions = EXTENSIONS.get_or_init(|| {
        let registered: Vec<_> = yard::dev::extensions()
            .into_iter()
            .filter(|(name, _)| *name == "window_options_tour")
            .collect();
        assert_eq!(
            registered.len(),
            1,
            "register examples/window_options_tour exactly once in dev review"
        );
        registered
    });
    TourSpec::simple("window_options_tour", PREFIX, ENV, "sizes", extensions)
        .with_expected_titles(&[TITLE])
}

// All tests in this binary take the tour lock while changing these variables.
struct Environment {
    variables: Vec<(&'static str, Option<OsString>)>,
    working_directory: PathBuf,
}

impl Environment {
    fn new() -> Self {
        Self {
            variables: Vec::new(),
            working_directory: env::current_dir().unwrap(),
        }
    }

    fn set(&mut self, key: &'static str, value: Option<&std::ffi::OsStr>) {
        self.variables.push((key, env::var_os(key)));
        // SAFETY: the tour lock serializes the tests that read or change this environment.
        unsafe {
            match value {
                Some(value) => env::set_var(key, value),
                None => env::remove_var(key),
            }
        }
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        // SAFETY: the caller still holds the tour lock.
        unsafe {
            for (key, value) in self.variables.drain(..).rev() {
                match value {
                    Some(value) => env::set_var(key, value),
                    None => env::remove_var(key),
                }
            }
        }
        env::set_current_dir(&self.working_directory).expect("restore working directory");
    }
}

#[test]
fn unset_draws_nothing_unknown_draws_one_refusal_card_and_warns() {
    let _lock = lock_tests();
    let mut environment = Environment::new();
    environment.set(ENV, None);
    let spec = spec();
    let baseline = BootedTour::open_custom(&[], None, &[], 16., 1400., 1200.).shaped_lines();

    for case in [None, Some("not-a-window-options-case")] {
        capture_logs_on_all_threads(|trace| {
            let mut tour = BootedTour::open_with_env(spec, case, 16., 1400., 1200.);
            let render = RenderTrace::default();
            tour.redraw_capturing(&render);
            assert_eq!(render.snapshot().cards, usize::from(case.is_some()));
            assert!(tour.visual().debug_bounds(spec.card_selector()).is_none());
            tour_cards_support::assert_refused_page(
                &mut tour,
                &baseline,
                "window_options_tour",
                case.is_some(),
            );
            assert_eq!(tour.cx.windows().len(), 1);
            let warned = trace.records().iter().any(|record| {
                record.level == log::Level::Warn
                    && (record.target.starts_with("window_options_tour")
                        || record.message.contains(ENV))
            }) || trace.lines().iter().any(|line| {
                line.level == tracing::Level::WARN
                    && (line.target.starts_with("window_options_tour")
                        || line.fields.values().any(|value| value == ENV))
            });
            assert_eq!(warned, case.is_some());
            tour.cx.quit();
            tour.cx.run_until_parked();
        });
    }
}

#[test]
fn each_case_draws_one_template_card_with_its_controls() {
    let _lock = lock_tests();
    let mut environment = Environment::new();
    environment.set(ENV, None);
    for (case, controls) in [
        ("sizes", &[SMALL, LARGE][..]),
        ("fullscreen", &[FULLSCREEN][..]),
        ("topmost", &[SECOND, TOPMOST][..]),
        ("titles", &[TITLED, RENAME, BLANK, RESET][..]),
    ] {
        let spec = spec().single_control();
        verify_tour_card_template_with_env(spec, case);
        let mut tour = BootedTour::open_with_env(spec, Some(case), 16., 1400., 1200.);
        let render = RenderTrace::default();
        tour.redraw_capturing(&render);
        assert_eq!(render.snapshot().cards, 1, "{case}");
        let lines = tour.shaped_lines();
        assert_eq!(
            lines.iter().filter(|line| line.as_str() == TITLE).count(),
            2
        );
        let mut visual = tour.visual();
        let card = bounds(&mut visual, spec.card_selector());
        for &(selector, label) in controls {
            assert!(
                contains_rect(card, bounds(&mut visual, selector)),
                "{case}: {selector}"
            );
            assert!(lines.iter().any(|line| line == label), "{case}: {label}");
        }
        for (selector, label) in CONTROLS {
            if !controls.contains(&(selector, label)) {
                assert!(
                    visual.debug_bounds(selector).is_none(),
                    "{case}: {selector}"
                );
            }
        }
    }
}

struct Tour {
    cx: TestAppContext,
    first: AnyWindowHandle,
    text: Arc<TextRecorder>,
}

impl Tour {
    fn visual(&self, window: AnyWindowHandle) -> VisualTestContext {
        VisualTestContext::from_window(window, &self.cx)
    }

    fn activate(&mut self, window: AnyWindowHandle) {
        self.visual(window)
            .update(|window, _| window.activate_window());
        draw(window, &mut self.cx);
    }

    fn press(&mut self, window: AnyWindowHandle, selector: &'static str) {
        self.activate(window);
        click(&mut self.visual(window), selector);
        draw(window, &mut self.cx);
    }

    fn opened_by(&mut self, selector: &'static str) -> AnyWindowHandle {
        let opened = self.opened_window_by(selector);
        tour_cards_support::open_requested_tour_pages(opened, &mut self.cx);
        opened
    }

    fn opened_window_by(&mut self, selector: &'static str) -> AnyWindowHandle {
        let before = self.cx.windows();
        self.press(self.first, selector);
        let after = self.cx.windows();
        assert_eq!(after.len(), before.len() + 1, "{selector}");
        after
            .into_iter()
            .find(|window| !before.contains(window))
            .unwrap()
    }

    fn assert_topmost_status(&mut self, window: AnyWindowHandle, expected: &str) {
        self.text.lines.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        draw(window, &mut self.cx);
        let lines = self.text.lines.lock().unwrap();
        assert!(
            lines.iter().any(
                |line| line.split_ascii_whitespace().last().is_some_and(|word| word
                    .trim_matches(|ch: char| !ch.is_ascii_alphabetic())
                    .eq_ignore_ascii_case(expected))
            ),
            "expected a status ending in {expected:?}, saw {lines:?}"
        );
    }
}

// TestApp owns a temporary Paths value. Boot the registered review extension in
// a fresh context using that home, with the same opener and menus as review.
fn exercise(case: &str, check: impl FnOnce(&mut Tour, &Trace)) {
    let extensions = tour_cards_support::instrument_extensions(spec().extensions);
    let text = Arc::new(TextRecorder::default());
    let mut cx =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
    let home_owner = TestApp::builder().boot(&mut cx.new_app());
    let paths = home_owner.paths();
    let home = paths.config_dir().parent().unwrap();
    let outside = home.with_file_name("outside-yard-home");
    let mut process = Environment::new();
    process.set(ENV, Some(case.as_ref()));
    process.set("YARD_HOME", Some(home.as_os_str()));
    let redirected = [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
        "XDG_RUNTIME_DIR",
        "TMPDIR",
        "TMP",
        "TEMP",
    ];
    for key in redirected {
        let dir = outside.join(key);
        fs::create_dir_all(&dir).unwrap();
        process.set(key, Some(dir.as_os_str()));
    }
    let working_directory = outside.join("working-directory");
    fs::create_dir_all(&working_directory).unwrap();
    env::set_current_dir(&working_directory).unwrap();

    capture_logs_on_all_threads(|trace| {
        cx.update(|cx| {
            let app = yard::startup::application();
            cx.set_app_identity(app.product.identifier, app.product.name);
            yard::menus::register_catalogs(cx);
            yard_app::init_with_backends(
                cx,
                app,
                paths,
                &extensions,
                yard::menus::menus,
                &RefCell::new(yard_app::OpenUrls::default()),
                yard_app::Backends {
                    tray_backend: Some(TrayBackend::memory()),
                    secret_store: Some(SecretStore::memory()),
                    autostart_backend: Some(AutostartBackend::memory()),
                },
            );
            yard_app::open_initial_windows(cx, app, paths);
        });
        cx.run_until_parked();
        let first = cx.update(|cx| {
            let [first] = cx.windows().try_into().expect("one initial window");
            first
        });
        tour_cards_support::open_requested_tour_pages(first, &mut cx);
        cx.simulate_window_resize(first, size(px(1000.), px(700.)));
        draw(first, &mut cx);
        let mut tour = Tour { cx, first, text };
        check(&mut tour, trace);
        tour.cx.quit();
        tour.cx.run_until_parked();

        if case == "titles" {
            let logs = format!(
                "{:?}\n{:?}\n{:?}",
                trace.groups(),
                trace.lines(),
                trace.records()
            );
            for title in [NOTES, DRAFT] {
                assert!(!logs.contains(title), "logs leaked {title:?}");
            }
        }
    });

    // Detect writes to conventional user/system configuration and scratch paths.
    // GPUI's platform and the integration backends above are in memory.
    let expected: BTreeSet<_> = redirected
        .into_iter()
        .map(|key| outside.join(key))
        .chain([working_directory])
        .collect();
    let actual = entries(&outside);
    assert_eq!(actual, expected, "{case} wrote outside YARD_HOME");
    for dir in actual {
        assert!(
            entries(&dir).is_empty(),
            "{case} wrote to {dir:?} outside YARD_HOME"
        );
    }
    assert_eq!(
        entries(home.parent().unwrap()),
        BTreeSet::from([home.to_path_buf(), outside]),
        "{case} wrote next to YARD_HOME"
    );
}

fn entries(path: &Path) -> BTreeSet<PathBuf> {
    fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

fn dimensions(width: f32, height: f32) -> Size<Pixels> {
    size(px(width), px(height))
}

fn work_area(width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(0.), px(0.)), dimensions(width, height))
}

fn groups(trace: &Trace, name: &str) -> Vec<yard_test::TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .collect()
}

fn assert_results(trace: &Trace, name: &str, window: AnyWindowHandle, expected: &[&str]) {
    let groups = groups(trace, name);
    assert_eq!(groups.len(), expected.len(), "{groups:#?}");
    let id = window.window_id().as_u64().to_string();
    for (group, expected) in groups.iter().zip(expected) {
        assert_eq!(group.fields["window"], id);
        let lines = trace.lines_in(group);
        let last = lines.last().expect("terminal lifecycle line");
        assert_eq!(last.level, tracing::Level::DEBUG);
        assert_eq!(last.fields["result"].trim_matches('"'), *expected);
    }
}

#[test]
fn sizes_open_real_windows_with_per_window_bounds_and_minimums() {
    let _lock = lock_tests();
    exercise("sizes", |tour, trace| {
        let observed = Rc::new(RefCell::new(Vec::new()));
        tour.cx.update(|cx| {
            let observed = observed.clone();
            yard_app::observe_window_creation(cx, move |options: &WindowOptions| {
                observed
                    .borrow_mut()
                    .push((options.window_bounds, options.window_min_size));
            });
        });

        for (selector, area, initial, minimum) in [
            (
                SMALL.0,
                work_area(1280., 800.),
                dimensions(480., 320.),
                dimensions(360., 240.),
            ),
            (
                LARGE.0,
                work_area(3500., 2400.),
                dimensions(3000., 2000.),
                dimensions(400., 300.),
            ),
            (
                LARGE.0,
                work_area(1280., 800.),
                dimensions(1280., 800.),
                dimensions(400., 300.),
            ),
        ] {
            tour.cx
                .update(|cx| yard_app::override_visible_area(cx, area));
            let opened = tour.opened_by(selector);
            assert_eq!(
                tour.visual(opened).update(|window, _| window.bounds().size),
                initial
            );
            let (bounds, passed_minimum) = observed.borrow_mut().pop().expect("platform creation");
            assert!(
                observed.borrow().is_empty(),
                "exactly one platform creation"
            );
            assert_eq!(bounds.unwrap().get_bounds().size, initial);
            assert_eq!(passed_minimum, Some(minimum));
        }

        let opened = groups(trace, "window-open");
        assert_eq!(opened.len(), 4);
        for (group, source, expected) in [
            (&opened[0], "default", None),
            (&opened[1], "window", Some((480., 320.))),
            (&opened[2], "window", Some((3000., 2000.))),
            (&opened[3], "window", Some((1280., 800.))),
        ] {
            let lines = trace.lines_in(group);
            let resolved: Vec<_> = lines
                .iter()
                .filter(|line| line.fields.contains_key("source"))
                .collect();
            assert_eq!(resolved.len(), 1, "{lines:#?}");
            assert_eq!(resolved[0].level, tracing::Level::DEBUG);
            assert_eq!(resolved[0].fields["source"].trim_matches('"'), source);
            if let Some((width, height)) = expected {
                assert_eq!(resolved[0].fields["width"].parse(), Ok(width));
                assert_eq!(resolved[0].fields["height"].parse(), Ok(height));
            }
        }
        assert!(trace.lines_in(&opened[3]).iter().any(|line| {
            line.level == tracing::Level::WARN
                && line.fields.get("reason").is_some_and(|reason| {
                    reason.trim_matches('"') == "fit-visible-area-and-minimum"
                })
        }));
    });
}

#[cfg(target_os = "macos")]
const FULLSCREEN_KEY: &str = "ctrl-cmd-f";
#[cfg(not(target_os = "macos"))]
const FULLSCREEN_KEY: &str = "f11";

#[test]
fn fullscreen_button_and_key_use_the_shell_action_on_the_card_window() {
    let _lock = lock_tests();
    exercise("fullscreen", |tour, trace| {
        tour.cx.update(|cx| defer_fullscreen_transitions(cx, true));
        let first = tour.first;
        tour.activate(first);
        dispatch(&mut tour.visual(first), "yard::NewWindow");
        tour.cx.run_until_parked();
        let windows = tour.cx.windows();
        assert_eq!(windows.len(), 2);
        let peer = windows.into_iter().find(|window| *window != first).unwrap();
        let mut visual = tour.visual(first);
        let normal = visual.update(|window, _| window.bounds().size);
        tour.press(first, FULLSCREEN.0);
        assert!(!visual.update(|window, _| window.is_fullscreen()));
        assert_eq!(groups(trace, "window-fullscreen").len(), 1);
        visual.simulate_keystrokes(FULLSCREEN_KEY);
        visual.run_until_parked();
        visual.update(complete_fullscreen_transition);
        visual.run_until_parked();
        assert!(visual.update(|window, _| window.is_fullscreen()));
        assert!(!tour.visual(peer).update(|window, _| window.is_fullscreen()));

        visual.update(|window, cx| {
            simulate_x11_fullscreen_bounds(window, work_area(1650., 1000.), cx)
        });
        visual.run_until_parked();
        assert_ne!(visual.update(|window, _| window.bounds().size), normal);
        visual.simulate_keystrokes(FULLSCREEN_KEY);
        visual.run_until_parked();
        assert!(visual.update(|window, _| window.is_fullscreen()));
        visual.update(complete_fullscreen_transition);
        visual.run_until_parked();
        assert!(!visual.update(|window, _| window.is_fullscreen()));
        assert_eq!(visual.update(|window, _| window.bounds().size), normal);
        assert!(!tour.visual(peer).update(|window, _| window.is_fullscreen()));
        assert_results(
            trace,
            "window-fullscreen",
            first,
            &["entered", "ignored", "exited"],
        );
    });
}

#[derive(Default)]
struct TopmostBackend {
    on: RefCell<BTreeSet<WindowId>>,
    unavailable: Cell<bool>,
}

struct FakeTopmost(Rc<TopmostBackend>);

impl AlwaysOnTopBackend for FakeTopmost {
    fn state(&self, window: &Window, _: &App) -> AlwaysOnTopState {
        if self.0.unavailable.get() {
            AlwaysOnTopState::Unavailable
        } else if self
            .0
            .on
            .borrow()
            .contains(&window.window_handle().window_id())
        {
            AlwaysOnTopState::On
        } else {
            AlwaysOnTopState::Off
        }
    }

    fn set(&self, window: &mut Window, on: bool, _: &mut App) -> AlwaysOnTopResult {
        if self.0.unavailable.get() {
            return AlwaysOnTopResult::Unavailable;
        }
        let id = window.window_handle().window_id();
        if on {
            self.0.on.borrow_mut().insert(id);
        } else {
            self.0.on.borrow_mut().remove(&id);
        }
        on.into()
    }
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
fn menu_topmost(cx: &App) -> (bool, bool) {
    cx.get_menus()
        .expect("GPUI menus")
        .into_iter()
        .find(|menu| menu.name == "Window")
        .expect("Window menu")
        .items
        .iter()
        .find_map(|item| match item {
            OwnedMenuItem::Action {
                name,
                action,
                checked,
                disabled,
                ..
            } if name == "Always on Top" && action.name() == "yard::ToggleAlwaysOnTop" => {
                Some((*checked, *disabled))
            }
            _ => None,
        })
        .expect("Always on Top item")
}

fn open_window_menu(tour: &mut Tour, window: AnyWindowHandle) -> (&'static str, usize) {
    let (_, _, items) = tour.visual(window).update(|window, cx| {
        yard_shell::menu_bar_a11y_nodes(window, cx).expect("drawn application menu bar")
    });
    let index = items
        .iter()
        .position(|(_, node)| node.label() == Some("Window"))
        .unwrap();
    let menu = [
        "app-menu-0",
        "app-menu-1",
        "app-menu-2",
        "app-menu-3",
        "app-menu-4",
        "app-menu-5",
        "app-menu-6",
    ][index];
    tour.press(window, menu);
    let (_, _, rows) = tour
        .visual(window)
        .update(|window, cx| yard_ui::Menu::a11y_nodes(window, cx).expect("open Window menu"));
    let index = rows
        .iter()
        .position(|(_, node)| node.label() == Some("Always on Top"))
        .unwrap();
    let row = &rows[index].1;
    let (checked, disabled) = tour.cx.read(menu_topmost);
    assert_eq!(
        row.toggled(),
        Some(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
    );
    assert_eq!(row.is_disabled(), disabled);
    (menu, index)
}

#[test]
fn topmost_card_and_menu_follow_the_active_window_and_show_unavailability() {
    let _lock = lock_tests();
    exercise("topmost", |tour, trace| {
        let backend = Rc::new(TopmostBackend::default());
        tour.cx.update(|cx| {
            set_always_on_top_backend(cx, Box::new(FakeTopmost(backend.clone())));
            #[cfg(target_os = "macos")]
            yard_shell::force_menu_bar(cx, true);
        });
        let first = tour.first;
        let second = tour.opened_by(SECOND.0);

        tour.activate(first);
        assert_eq!(tour.cx.read(menu_topmost), (false, false));
        tour.assert_topmost_status(first, "off");
        tour.press(first, TOPMOST.0);
        assert_eq!(*backend.on.borrow(), BTreeSet::from([first.window_id()]));
        assert_eq!(tour.cx.read(menu_topmost), (true, false));
        tour.assert_topmost_status(first, "on");

        tour.activate(second);
        assert_eq!(tour.cx.read(menu_topmost), (false, false));
        tour.assert_topmost_status(second, "off");
        let (menu, _) = open_window_menu(tour, second);
        tour.press(second, menu);
        tour.activate(first);
        assert_eq!(tour.cx.read(menu_topmost), (true, false));

        let (_, row) = open_window_menu(tour, first);
        let selector = [
            "menu-row-0",
            "menu-row-1",
            "menu-row-2",
            "menu-row-3",
            "menu-row-4",
            "menu-row-5",
            "menu-row-6",
            "menu-row-7",
            "menu-row-8",
            "menu-row-9",
        ][row];
        tour.press(first, selector);
        assert!(backend.on.borrow().is_empty());
        assert_eq!(tour.cx.read(menu_topmost), (false, false));
        tour.assert_topmost_status(first, "off");

        backend.unavailable.set(true);
        tour.activate(second);
        tour.activate(first);
        assert_eq!(tour.cx.read(menu_topmost), (false, true));
        tour.assert_topmost_status(first, "unavailable");
        let (menu, _) = open_window_menu(tour, first);
        tour.press(first, menu);
        assert_results(trace, "window-always-on-top", first, &["on", "off"]);
    });
}

fn assert_drawn_title(tour: &mut Tour, window: AnyWindowHandle, title: &str) {
    let mut visual = tour.visual(window);
    visual.update(yard_ui::debug_enable_production_a11y);
    draw(window, &mut tour.cx);
    assert_eq!(visual.window_title().as_deref(), Some(title));
    assert!(visual.debug_bounds("page-tabs").is_none());
    assert!(visual.debug_bounds("window-title").is_some());
    let frames = visual.update(yard_ui::debug_take_production_a11y_updates);
    let frame = frames.last().expect("production AccessKit frame");
    assert!(
        frame
            .nodes
            .iter()
            .any(|(_, node)| node.role() == gpui::Role::Label && node.label() == Some(title)),
        "missing drawn title label {title:?}"
    );
    assert!(
        !frame
            .nodes
            .iter()
            .any(|(_, node)| node.role() == gpui::Role::Tab),
        "no root tab when no page is open"
    );
}

fn assert_native_title_under_page(tour: &mut Tour, window: AnyWindowHandle, title: &str) {
    let mut visual = tour.visual(window);
    draw(window, &mut tour.cx);
    assert_eq!(visual.window_title().as_deref(), Some(title));
    assert!(visual.debug_bounds("window-title").is_none());
    assert!(
        visual
            .debug_bounds("page-tab:tour:window_options_tour")
            .is_some()
    );
}

#[test]
fn titles_change_only_the_second_window_and_stay_out_of_logs() {
    let _lock = lock_tests();
    exercise("titles", |tour, trace| {
        let default = yard::startup::application().product.name;
        let first = tour.first;
        assert_native_title_under_page(tour, first, default);
        let opening_titles = Rc::new(RefCell::new(Vec::new()));
        tour.cx.update(|cx| {
            let opening_titles = opening_titles.clone();
            yard_app::observe_window_creation(cx, move |options| {
                opening_titles
                    .borrow_mut()
                    .push(options.titlebar.as_ref().and_then(|bar| bar.title.clone()));
            });
        });
        let second = tour.opened_window_by(TITLED.0);
        assert_eq!(*opening_titles.borrow(), [Some(NOTES.into())]);
        assert_drawn_title(tour, second, NOTES);
        assert_native_title_under_page(tour, first, default);
        for (control, expected) in [
            (RENAME, DRAFT),
            (BLANK, default),
            (RENAME, DRAFT),
            (RESET, default),
        ] {
            tour.press(first, control.0);
            assert_drawn_title(tour, second, expected);
            assert_native_title_under_page(tour, first, default);
        }

        let set = groups(trace, "window-title-set");
        let id = second.window_id().as_u64().to_string();
        assert!(set.len() >= 4, "{set:#?}");
        for (group, own) in set[set.len() - 4..]
            .iter()
            .zip(["true", "false", "true", "false"])
        {
            assert_eq!(group.fields.len(), 2, "{group:#?}");
            assert_eq!(group.fields["window"], id);
            assert_eq!(group.fields["own"], own);
        }
    });
}
