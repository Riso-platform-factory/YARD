#![cfg(feature = "dev")]

mod tour_cards_support;

use gpui::{App, Modifiers};
use serde_json::json;
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use tour_cards_support::{
    BootedTour, TourSpec, lock_tests, verify_tour_card_template,
    verify_tour_card_template_with_env,
    window_bars_support::{BODY, bounds, dispatch},
};
use yard_shell::Extension;

fn init_a11y_tour(cx: &mut App, ext: &Extension) {
    a11y_tour::init(cx, ext, yard::startup::application().product);
}

fn init_external_open_tour(cx: &mut App, ext: &Extension) {
    external_open_tour::init(cx, ext, yard::startup::application().url_scheme);
}

fn settle_data_tour(tour: &mut BootedTour) {
    tour.cx.executor().allow_parking();
    for _ in 0..200 {
        let lines = tour.shaped_lines();
        if lines.iter().any(|line| line.contains("ok")) {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("data_tour did not finish initial SQLite load with `ok`");
}

struct ExternalOpenTempGuard {
    before: BTreeSet<PathBuf>,
}

impl ExternalOpenTempGuard {
    fn capture() -> Self {
        Self {
            before: Self::matching_dirs(),
        }
    }

    fn matching_dirs() -> BTreeSet<PathBuf> {
        let prefix = format!("yard-external-open-tour-{}-", std::process::id());
        fs::read_dir(std::env::temp_dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(&prefix))
            })
            .collect()
    }
}

impl Drop for ExternalOpenTempGuard {
    fn drop(&mut self) {
        for dir in Self::matching_dirs().difference(&self.before) {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

struct LocalHttpOrigin {
    url: String,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl LocalHttpOrigin {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback HTTP fixture");
        listener
            .set_nonblocking(true)
            .expect("set loopback listener nonblocking");
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // Accepted sockets inherit non-blocking mode on Windows and macOS; drain headers before closing to avoid resets.
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                        let mut request = Vec::new();
                        let mut buf = [0u8; 512];
                        loop {
                            match stream.read(&mut buf) {
                                Ok(0) | Err(_) => break,
                                Ok(read) => {
                                    request.extend_from_slice(&buf[..read]);
                                    if request.windows(4).any(|window| window == b"\r\n\r\n") {
                                        break;
                                    }
                                }
                            }
                        }
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
                        );
                        let _ = stream.flush();
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            url: format!("http://{addr}/"),
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for LocalHttpOrigin {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

const A11Y_PREFS_TOUR: TourSpec = TourSpec::simple(
    "a11y_prefs_tour",
    "a11y-prefs-tour",
    "A11Y_PREFS_TOUR",
    "on",
    &[("a11y_prefs_tour", a11y_prefs_tour::init)],
)
.single_control()
.with_extra_children(&["text-field-box"]);

const A11Y_TOUR: TourSpec = TourSpec::simple(
    "a11y_tour",
    "a11y-tour",
    "A11Y_TOUR",
    "1",
    &[("a11y_tour", init_a11y_tour)],
)
.min_groups(2)
.without_status()
.with_extra_children(&["ICON-GenericRestore", "tour-tabs", "text-field-box"])
.with_non_card_texts(&["Accessibility tour"])
.with_bar_small_labels(1);

const AUTOSTART_TOUR: TourSpec = TourSpec::simple(
    "autostart_tour",
    "autostart-tour",
    "AUTOSTART_TOUR",
    "1",
    &[("autostart_tour", autostart_tour::init)],
);

const CACHE_TOUR: TourSpec = TourSpec::simple(
    "cache_tour",
    "cache-tour",
    "CACHE_TOUR",
    "1",
    &[("cache_tour", cache_tour::init)],
)
.single_control();

const CLOSE_TOUR: TourSpec = TourSpec::simple(
    "close_tour",
    "close-tour",
    "CLOSE_TOUR",
    "on",
    &[("close_tour", close_tour::init)],
);

const COLORS_TOUR: TourSpec = TourSpec::simple(
    "colors_tour",
    "colors-tour",
    "COLORS_TOUR",
    "on",
    &[("colors_tour", colors_tour::init)],
)
.without_status()
.without_buttons();

const DATA_TOUR: TourSpec = TourSpec::simple(
    "data_tour",
    "data-tour",
    "DATA_TOUR",
    "on",
    &[
        ("data_peer", data_tour::peer),
        ("data_tour", data_tour::init),
    ],
)
.with_after_boot(settle_data_tour)
.with_expected_titles(&["Data store"]);

const EXTERNAL_OPEN_TOUR: TourSpec = TourSpec::simple(
    "external_open_tour",
    "external-open-tour",
    "EXTERNAL_OPEN_TOUR",
    "1",
    &[("external_open_tour", init_external_open_tour)],
)
.min_groups(2);

const FILE_DIALOG_TOUR: TourSpec = TourSpec::simple(
    "file_dialog_tour",
    "file-dialog-tour",
    "FILE_DIALOG_TOUR",
    "open",
    &[("file_dialog_tour", file_dialog_tour::init)],
)
.single_control();

const HTTP_TOUR: TourSpec = TourSpec::simple(
    "http_tour",
    "http-tour",
    "HTTP_TOUR",
    "http://127.0.0.1:9/",
    &[("http_tour", http_tour::init)],
)
.single_control();

const I18N_TOUR: TourSpec = TourSpec::simple(
    "i18n_tour",
    "i18n-tour",
    "I18N_TOUR",
    "1",
    &[("i18n_tour", i18n_tour::init)],
);

const ICONS_TOUR: TourSpec = TourSpec::simple(
    "icons_tour",
    "icons-tour",
    "ICONS_TOUR",
    "on",
    &[("icons_tour", icons_tour::init)],
)
.min_groups(2)
.without_status()
.with_extra_children(&["ICON-icons_tour.orbit", "icon-choice"]);

const KEYBOARD_LAYOUT_TOUR: TourSpec = TourSpec::simple(
    "keyboard_layout_tour",
    "keyboard-layout-tour",
    "KEYBOARD_LAYOUT_TOUR",
    "1",
    &[("keyboard_layout_tour", keyboard_layout_tour::init)],
)
.without_buttons();

#[test]
fn batch1_a11y_prefs_tour() {
    let _lock = lock_tests();

    // Check 6: README Part A first case (dark mode + high_contrast live switch) and toast button.
    let mut tour = BootedTour::open(A11Y_PREFS_TOUR, true, 16., 1400., 1600.);
    let initial = tour.shaped_lines();
    assert!(
        initial.iter().any(|line| line.contains("One Dark"))
            && initial.iter().any(|line| line.contains("High contrast")),
        "a11y_prefs_tour: expected active theme and High contrast readout; got {initial:?}",
    );
    tour.app.write_settings(
        &mut tour.cx,
        json!({
            "theme": { "mode": "dark", "ui_font_size": 16, "ui_density": "default" },
            "accessibility": { "high_contrast": "on", "scale_text": false }
        }),
    );
    let updated = tour.shaped_lines();
    assert!(
        updated
            .iter()
            .any(|line| line.contains("Dark High Contrast")),
        "a11y_prefs_tour: enabling high_contrast must switch theme readout to Dark High Contrast; got {updated:?}",
    );
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    drop(visual);
    tour.activate_nth_button_in(body, 0);
    let has_toast = tour
        .visual()
        .update(|window, cx| yard_shell::has_toast(window, cx));
    assert!(
        has_toast,
        "a11y_prefs_tour: activating Show toast must display a toast",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(A11Y_PREFS_TOUR);
}

#[test]
fn batch1_a11y_tour() {
    let _lock = lock_tests();

    // Check 6: README first cases (status bar item, Select next choice button, Refresh icon button, choices).
    let mut tour = BootedTour::open(A11Y_TOUR, true, 16., 1400., 1600.);
    let lines = tour.shaped_lines();
    for expected in [
        "Select next choice",
        "Overview",
        "Details",
        "First choice",
        "Second choice",
        "Third choice",
    ] {
        assert!(
            lines.iter().any(|line| line == expected),
            "a11y_tour: expected {expected:?} in shaped text; got {lines:?}",
        );
    }
    let mut visual = tour.visual();
    assert!(
        visual.debug_bounds("yard-item-a11y-tour-status").is_some(),
        "a11y_tour: status bar item `yard-item-a11y-tour-status` must remain registered",
    );
    assert!(
        visual.debug_bounds("ICON-GenericRestore").is_some(),
        "a11y_tour: Refresh icon button (`ICON-GenericRestore`) must remain drawn",
    );
    let body = bounds(&mut visual, BODY);
    drop(visual);
    tour.activate_nth_button_in(body, 0);
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(A11Y_TOUR);
}

#[test]
fn batch1_autostart_tour() {
    let _lock = lock_tests();

    // Check 6: README first case ("Click Enable twice -> Enabled on both clicks").
    let mut tour = BootedTour::open(AUTOSTART_TOUR, true, 16., 1400., 1600.);
    tour.cx.run_until_parked();
    let initial = tour.shaped_lines();
    assert!(
        initial.iter().any(|line| line.contains("Disabled")),
        "autostart_tour: initial status in memory backend must report Disabled; got {initial:?}",
    );
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    drop(visual);
    tour.activate_nth_button_in(body, 0);
    tour.cx.run_until_parked();
    let after_first = tour.shaped_lines();
    assert!(
        after_first.iter().any(|line| line.contains("Enabled")),
        "autostart_tour: clicking Enable must report Enabled; got {after_first:?}",
    );
    tour.activate_nth_button_in(body, 0);
    tour.cx.run_until_parked();
    let after_second = tour.shaped_lines();
    assert!(
        after_second.iter().any(|line| line.contains("Enabled")),
        "autostart_tour: clicking Enable a second time must stay Enabled; got {after_second:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(AUTOSTART_TOUR);
}

#[test]
fn batch1_cache_tour() {
    let _lock = lock_tests();

    // Check 6: README "Under a home" case (`hello.txt` written in `<home>/cache/cache_tour` + Reveal).
    let mut tour = BootedTour::open(CACHE_TOUR, true, 16., 1400., 1600.);
    let expected_dir = tour.app.paths().cache_dir().join("cache_tour");
    let hello_file = expected_dir.join("hello.txt");
    assert!(!hello_file.exists(), "cache sample waits for Write sample");
    {
        let mut visual = tour.visual();
        tour_cards_support::window_bars_support::click(&mut visual, "cache-tour-write-sample");
    }
    tour.redraw();
    assert_eq!(
        fs::read_to_string(&hello_file).expect("cache_tour must write hello.txt"),
        "Hello from the cache tour.\n",
    );
    let lines = tour.shaped_lines();
    let dir_str = expected_dir.display().to_string();
    assert!(
        lines.iter().any(|line| line.contains(&dir_str))
            && lines.iter().any(|line| line.contains("hello.txt written"))
            && lines.iter().any(|line| line == "Reveal"),
        "cache_tour: card must show cache folder {dir_str:?}, `hello.txt written`, and `Reveal` button; got {lines:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(CACHE_TOUR);
}

#[test]
fn batch1_close_tour() {
    let _lock = lock_tests();

    // Check 6: README "Edit and close" first case (`ready` -> click Edit -> `edited` -> click Save -> `saved`).
    let mut tour = BootedTour::open(CLOSE_TOUR, true, 16., 1400., 1600.);
    let initial = tour.shaped_lines();
    assert!(
        initial.iter().any(|line| line.contains("ready")),
        "close_tour: card must start in `ready` state; got {initial:?}",
    );
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    drop(visual);
    tour.activate_nth_button_in(body, 0);
    let edited = tour.shaped_lines();
    assert!(
        edited.iter().any(|line| line.contains("edited")),
        "close_tour: activating Edit must update status to `edited`; got {edited:?}",
    );
    tour.activate_nth_button_in(body, 1);
    let saved = tour.shaped_lines();
    assert!(
        saved.iter().any(|line| line.contains("saved")),
        "close_tour: activating Save must update status to `saved`; got {saved:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(CLOSE_TOUR);
}

#[test]
fn batch1_colors_tour() {
    let _lock = lock_tests();

    // Check 6: README first case (dark mode: `colors_tour.accent` == `border_focused`, `colors_tour.badge` registered).
    let mut tour = BootedTour::open(COLORS_TOUR, true, 16., 1400., 1600.);
    let lines = tour.shaped_lines();
    for id in ["colors_tour.accent", "colors_tour.badge", "border_focused"] {
        assert!(
            lines.iter().any(|line| line.contains(id)),
            "colors_tour: expected swatch label {id:?} in shaped text; got {lines:?}",
        );
    }
    tour.cx.read(|cx| {
        let accent = yard_ui::color("colors_tour.accent", cx).expect("colors_tour.accent");
        let focused = yard_ui::color("border_focused", cx).expect("border_focused");
        let badge = yard_ui::color("colors_tour.badge", cx);
        assert_eq!(
            accent, focused,
            "colors_tour: in dark mode `colors_tour.accent` must match `border_focused`",
        );
        assert!(
            badge.is_some(),
            "colors_tour: `colors_tour.badge` must be registered",
        );
    });
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(COLORS_TOUR);
}

#[test]
fn batch1_data_tour() {
    let _lock = lock_tests();

    // Check 6: README first case ("Keep notes across restarts": starts `ok`, Add note -> `Note 1 (not done)`).
    let mut tour = BootedTour::open(DATA_TOUR, true, 16., 1400., 1600.);
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    drop(visual);
    tour.activate_nth_button_in(body, 0);
    let mut saw_note = false;
    for _ in 0..200 {
        let lines = tour.shaped_lines();
        if lines.iter().any(|line| line.contains("Note 1 (not done)")) {
            saw_note = true;
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        saw_note,
        "data_tour: activating Add note must insert and display `Note 1 (not done)`; got {:?}",
        tour.shaped_lines(),
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(DATA_TOUR);
}

#[test]
fn batch1_external_open_tour() {
    let _lock = lock_tests();
    let _temp_cleanup = ExternalOpenTempGuard::capture();

    // Check 6: README first row ("Open HTTPS" -> `open_url("https://example.com/")` -> `opened`).
    let mut tour = BootedTour::open(EXTERNAL_OPEN_TOUR, true, 16., 1400., 2400.);
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    drop(visual);
    tour.activate_nth_button_in(body, 0);
    assert_eq!(
        tour.cx.opened_url(),
        Some("https://example.com/".to_owned()),
        "external_open_tour: activating Open HTTPS must hand off https://example.com/",
    );
    let lines = tour.shaped_lines();
    assert!(
        lines.iter().any(|line| line.contains("opened")),
        "external_open_tour: activating Open HTTPS must report `opened`; got {lines:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(EXTERNAL_OPEN_TOUR);
}

#[test]
fn batch1_file_dialog_tour() {
    let _lock = lock_tests();

    // Check 6: README first row (`FILE_DIALOG_TOUR=open`: click Open file -> choose one file -> path shown).
    let mut tour = BootedTour::open(FILE_DIALOG_TOUR, true, 16., 1400., 1600.);
    let initial = tour.shaped_lines();
    assert!(
        initial.iter().any(|line| line == "Open file"),
        "file_dialog_tour: `open` case must label its button `Open file`; got {initial:?}",
    );
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    drop(visual);
    tour.activate_nth_button_in(body, 0);
    assert!(
        tour.cx.did_prompt_for_paths(),
        "file_dialog_tour: clicking Open file must open a path prompt",
    );
    let chosen = PathBuf::from("/tmp/yard-file-dialog-tour-sample.txt");
    let chosen_display = chosen.display().to_string();
    tour.cx
        .simulate_path_prompt_response(move |_| Some(vec![chosen]));
    tour.cx.run_until_parked();
    let after = tour.shaped_lines();
    assert!(
        after.iter().any(|line| line.contains(&chosen_display)),
        "file_dialog_tour: chosen path {chosen_display:?} must appear on the card; got {after:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(FILE_DIALOG_TOUR);
}

#[test]
fn batch1_http_tour() {
    let _lock = lock_tests();
    let origin = LocalHttpOrigin::start();

    // Check 6: README Fetch flow against a local loopback HTTP origin (`200` and `5 bytes`).
    let mut tour = BootedTour::open_custom(
        HTTP_TOUR.extensions,
        Some(("HTTP_TOUR", &origin.url)),
        &[("NO_PROXY", "127.0.0.1"), ("no_proxy", "127.0.0.1")],
        16.,
        1400.,
        1600.,
    );
    tour.cx.executor().allow_parking();
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    drop(visual);
    tour.activate_nth_button_in(body, 0);

    let mut completed = false;
    for _ in 0..200 {
        let lines = tour.shaped_lines();
        if lines
            .iter()
            .any(|line| line.contains("200") && line.contains("5 bytes"))
        {
            completed = true;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        completed,
        "http_tour: clicking Fetch must report HTTP 200 and 5 bytes; got {:?}",
        tour.shaped_lines(),
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template_with_env(HTTP_TOUR, &origin.url);
}

#[test]
fn batch1_i18n_tour() {
    let _lock = lock_tests();

    // Check 6: README steps 1-2 (English greeting + plural counts, then Change language -> Vietnamese).
    let mut tour = BootedTour::open(I18N_TOUR, true, 16., 1400., 1600.);
    let en_lines = tour.shaped_lines();
    for expected in [
        "Hello",
        "Welcome, Linh!",
        "0 items",
        "1 item",
        "2 items",
        "5 items",
        "Change language",
    ] {
        assert!(
            en_lines.iter().any(|line| line.contains(expected)),
            "i18n_tour: expected English text {expected:?}; got {en_lines:?}",
        );
    }
    let mut visual = tour.visual();
    let body = bounds(&mut visual, BODY);
    drop(visual);
    // System (None) -> "en" -> "vi"
    tour.activate_nth_button_in(body, 0);
    tour.activate_nth_button_in(body, 0);
    let vi_lines = tour.shaped_lines();
    assert!(
        vi_lines.iter().any(|line| line.contains("Xin chào"))
            && vi_lines.iter().any(|line| line.contains("Chào mừng Linh!")),
        "i18n_tour: cycling language to Vietnamese must update card text; got {vi_lines:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(I18N_TOUR);
}

#[test]
fn batch1_icons_tour() {
    let _lock = lock_tests();

    // Check 6: README case 1 (registered `icons_tour.beacon` & `icons_tour.orbit`, orbit toggle button hides Beacon tab).
    let mut tour = BootedTour::open(ICONS_TOUR, true, 16., 1400., 1600.);
    tour.cx.read(|cx| {
        assert!(
            yard_ui::icon_id(cx, "icons_tour.beacon").is_some(),
            "icons_tour: `icons_tour.beacon` must be registered",
        );
        assert!(
            yard_ui::icon_id(cx, "icons_tour.orbit").is_some(),
            "icons_tour: `icons_tour.orbit` must be registered",
        );
    });
    let mut visual = tour.visual();
    let toggle_bounds = visual
        .debug_bounds("ICON-icons_tour.orbit")
        .expect("icons_tour: orbit IconButton (`ICON-icons_tour.orbit`) must be drawn");
    assert!(
        visual.debug_bounds("icon-choice").is_some(),
        "icons_tour: icon-choice Dropdown must be drawn",
    );
    assert!(
        visual.debug_bounds("CLOSE-beacon").is_some(),
        "icons_tour: Beacon tab (`CLOSE-beacon`) must start visible",
    );
    visual.simulate_click(toggle_bounds.center(), Modifiers::default());
    drop(visual);
    tour.redraw();
    assert!(
        tour.visual().debug_bounds("CLOSE-beacon").is_none(),
        "icons_tour: clicking orbit IconButton must hide the Beacon tab",
    );
    let mut visual = tour.visual();
    let toggle_bounds = bounds(&mut visual, "ICON-icons_tour.orbit");
    visual.simulate_click(toggle_bounds.center(), Modifiers::default());
    drop(visual);
    tour.redraw();
    assert!(
        tour.visual().debug_bounds("CLOSE-beacon").is_some(),
        "icons_tour: clicking orbit IconButton again must restore the Beacon tab",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(ICONS_TOUR);
}

#[test]
fn batch1_keyboard_layout_tour() {
    let _lock = lock_tests();

    // Check 6: README first case (shows layout id/name, bindings count, `none yet`, and updates on Bracket action).
    let mut tour = BootedTour::open(KEYBOARD_LAYOUT_TOUR, true, 16., 1400., 1600.);
    let initial = tour.shaped_lines();
    assert!(
        initial.iter().any(|line| line.contains("none yet"))
            && initial.iter().any(|line| line.contains("Bindings")),
        "keyboard_layout_tour: initial card must show Bindings count and `none yet`; got {initial:?}",
    );
    let mut visual = tour.visual();
    dispatch(&mut visual, "keyboard_layout_tour::Bracket");
    drop(visual);
    let after = tour.shaped_lines();
    assert!(
        after
            .iter()
            .any(|line| line.contains("keyboard_layout_tour::Bracket")),
        "keyboard_layout_tour: firing Bracket must update Last action readout; got {after:?}",
    );
    drop(tour);

    // Checks 1-5: tour card template.
    verify_tour_card_template(KEYBOARD_LAYOUT_TOUR);
}
