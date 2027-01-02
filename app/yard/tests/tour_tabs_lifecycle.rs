#![cfg(feature = "dev")]
mod tour_tabs_support;
mod window_bars_support;
use gpui::TestAppContext;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::collections::BTreeSet;
use std::time::Duration;
use tour_tabs_support::*;
use yard_shell::Extension;
use yard_test::{TestApp, capture_trace};

yard_test::install_before_main!();

#[gpui::test]
fn invalid_close_case_is_inert_and_valid_registration_is_nested_once(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        for case in ["invalid", "on", "cancel"] {
            let _env = Environment::new(&[("CLOSE_TOUR", case)]);
            let mut run = cx.new_app();
            let mark = trace.groups().len();
            let app = boot(&mut run);
            if case == "invalid" {
                assert!(
                    nodes(&app, &mut run)
                        .iter()
                        .any(|(_, node)| node.label() == Some("Unknown or refused tour case"))
                );
            } else {
                close(&app, &mut run, "close_tour");
                open(&app, &mut run, "close_tour");
            }
            let groups = trace.groups();
            let groups = &groups[mark..];
            let registrations: Vec<_> = groups
                .iter()
                .filter(|group| {
                    group.name == "close-guard-register"
                        && group.fields.get("extension").map(String::as_str) == Some("close_tour")
                })
                .collect();
            if case == "invalid" {
                assert!(registrations.is_empty());
                assert!(!groups.iter().any(|group| group.name == "close-tour-init"));
            } else {
                assert_eq!(registrations.len(), 1);
                let parent = groups
                    .iter()
                    .find(|group| Some(group.id) == registrations[0].parent)
                    .expect("registration parent");
                assert_eq!(parent.name, "close-tour-init");
                assert_eq!(parent.fields.get("case").map(String::as_str), Some(case));
            }
        }
    });
}

#[gpui::test]
fn case_and_stop_logging_remain_stable_over_twenty_isolated_runs(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        for _ in 0..20 {
            let mut run = cx.new_app();
            run.executor().allow_parking();
            let app = boot(&mut run);
            let mark = trace.groups().len();
            open(&app, &mut run, "websocket_tour");
            activate_case(&app, &mut run, "events");
            close(&app, &mut run, "websocket_tour");
            let groups = trace.groups();
            let groups = &groups[mark..];
            assert!(groups.iter().any(|g| g.name == "websocket-tour-init"));
            assert!(groups.iter().any(|g| g.name == "tour-case"
                && g.level == tracing::Level::INFO
                && g.fields.get("case").map(String::as_str) == Some("events")));
            for reason in ["case", "close"] {
                assert!(groups.iter().any(|g| g.name == "tour-stop"
                    && g.level == tracing::Level::DEBUG
                    && g.fields.get("reason").map(String::as_str) == Some(reason)));
            }
        }
    });
}

#[gpui::test]
fn every_page_initializer_registers_without_files_services_or_init_trace(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        for (name, init) in yard::dev::extensions()
            .into_iter()
            .filter(|(n, _)| EXPECTED.iter().any(|e| e.name == *n && !e.own_window))
        {
            let mut run = cx.new_app();
            run.executor().allow_parking();
            let app = TestApp::builder()
                .application(yard::startup::application())
                .boot(&mut run);
            let root = app.paths().config_dir().parent().unwrap();
            let before = files(root);
            let mark = trace.groups().len();
            run.update(|cx| {
                let ext = Extension::new(cx, name).unwrap();
                driver::remember(cx, name, &ext);
                init(cx, &ext);
            });
            run.run_until_parked();
            assert!(
                files(root) == before,
                "{name}: init wrote a file before its page was opened"
            );
            assert_eq!(
                app.tray_backend().icon_size(),
                None,
                "{name}: init added a tray icon"
            );
            assert!(
                run.read(|cx| yard_shell::global_shortcuts_backend(cx)
                    .unwrap()
                    .active_chords()
                    .is_empty()),
                "{name}: init registered a system shortcut"
            );
            assert!(
                !trace.groups()[mark..]
                    .iter()
                    .any(|g| g.name.ends_with("-init")
                        || matches!(
                            g.name.as_str(),
                            "secret" | "system-events-start" | "system-keep-awake-request"
                        )),
                "{name}: init started work"
            );
            assert!(
                !nodes(&app, &mut run)
                    .iter()
                    .any(|(_, n)| n.label() == Some("Accessibility tour")),
                "{name}: init added a status item"
            );
            assert!(
                app.visual(&run).debug_bounds("yard-status-bar").is_none(),
                "{name}: init contributed a status bar item"
            );
            // Registration is required even when no variable was set.
            open(&app, &mut run, name);
        }
    });
}

#[gpui::test]
fn cache_init_and_open_both_wait_for_write_sample_button(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[("CACHE_TOUR", "1")]);
        let app = TestApp::builder()
            .application(yard::startup::application())
            .boot(cx);
        let root = app.paths().config_dir().parent().unwrap().to_owned();
        let before = files(&root);
        cx.update(|cx| {
            let ext = Extension::new(cx, "cache_tour").unwrap();
            driver::remember(cx, "cache_tour", &ext);
            cache_tour::init(cx, &ext);
        });
        assert!(
            files(&root) == before,
            "cache init must not write hello.txt"
        );
        assert!(
            trace.group("cache-tour-init").is_none(),
            "init trace belongs to first page selection"
        );
        open(&app, cx, "cache_tour");
        assert!(
            !app.paths()
                .cache_dir()
                .join("cache_tour/hello.txt")
                .exists()
        );
        click(&app, cx, "cache-tour-write-sample");
        assert_eq!(
            std::fs::read_to_string(app.paths().cache_dir().join("cache_tour/hello.txt")).unwrap(),
            "Hello from the cache tour.\n"
        );
    });
}

#[gpui::test]
fn secrets_init_does_not_even_attempt_cleanup(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[("SECRETS_TOUR", "1")]);
        let app = TestApp::builder()
            .application(yard::startup::application())
            .boot(cx);
        let mark = trace.groups().len();
        cx.update(|cx| {
            let ext = Extension::new(cx, "secrets_tour").unwrap();
            driver::remember(cx, "secrets_tour", &ext);
            secrets_tour::init(cx, &ext);
        });
        cx.run_until_parked();
        assert!(
            !trace.groups()[mark..].iter().any(|g| g.name == "secret"),
            "secrets cleanup must wait for Start clean"
        );
        assert!(trace.group("secrets-tour-init").is_none());
        assert_eq!(app.tray_backend().icon_size(), None);
    });
}

#[gpui::test]
fn opening_logs_init_once_and_a11y_status_is_removed_on_close(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        assert!(trace.group("a11y-tour-init").is_none());
        open(&app, cx, "a11y_tour");
        assert!(trace.group("a11y-tour-init").is_some());
        assert!(
            nodes(&app, cx)
                .iter()
                .any(|(_, n)| n.label() == Some("Accessibility tour"))
        );
        open(&app, cx, "cache_tour");
        assert!(
            !nodes(&app, cx)
                .iter()
                .any(|(_, n)| n.label() == Some("Accessibility tour")),
            "status zone follows the selected page"
        );
        open(&app, cx, "a11y_tour");
        assert_eq!(
            trace
                .groups()
                .iter()
                .filter(|g| g.name == "a11y-tour-init")
                .count(),
            1
        );
        close(&app, cx, "a11y_tour");
        assert!(
            !nodes(&app, cx)
                .iter()
                .any(|(_, n)| n.label() == Some("Accessibility tour"))
        );
        group(
            trace,
            "tour-stop",
            tracing::Level::DEBUG,
            &[("tour", "a11y_tour"), ("reason", "close")],
        );
    });
}

// These are the same public OS observations used by tour_cards_websocket.
#[cfg(target_os = "macos")]
fn ports() -> BTreeSet<u16> {
    let output = std::process::Command::new("lsof")
        .args([
            "-Fn",
            "-nP",
            "-a",
            "-p",
            &std::process::id().to_string(),
            "-iTCP",
            "-sTCP:LISTEN",
        ])
        .output()
        .expect("lsof for this test process");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|s| s.strip_prefix("n127.0.0.1:"))
        .filter_map(|p| p.parse().ok())
        .collect()
}
#[cfg(target_os = "linux")]
fn ports() -> BTreeSet<u16> {
    let sockets: BTreeSet<_> = std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|e| std::fs::read_link(e.ok()?.path()).ok())
        .filter_map(|p| {
            p.to_str()?
                .strip_prefix("socket:[")?
                .strip_suffix(']')
                .map(str::to_owned)
        })
        .collect();
    std::fs::read_to_string("/proc/self/net/tcp")
        .unwrap()
        .lines()
        .filter_map(|l| {
            let c: Vec<_> = l.split_whitespace().collect();
            if c.len() > 9 && c[3] == "0A" && sockets.contains(c[9]) {
                c[1].strip_prefix("0100007F:")
                    .and_then(|p| u16::from_str_radix(p, 16).ok())
            } else {
                None
            }
        })
        .collect()
}
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn closing_websocket_page_releases_its_real_loopback_listener_and_reopens(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        let before = ports();
        open(&app, cx, "websocket_tour");
        let added: Vec<_> = ports().difference(&before).copied().collect();
        assert_eq!(added.len(), 1, "opening must start one loopback server");
        close(&app, cx, "websocket_tour");
        // Socket shutdown is on an OS worker; bounded polling observes actual release.
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while ports().contains(&added[0]) && std::time::Instant::now() < deadline {
            std::thread::yield_now();
            cx.run_until_parked();
        }
        assert!(
            !ports().contains(&added[0]),
            "a kept page view must release the listener on close"
        );
        group(
            trace,
            "tour-stop",
            tracing::Level::DEBUG,
            &[("tour", "websocket_tour"), ("reason", "close")],
        );
        open(&app, cx, "websocket_tour");
        assert_eq!(
            ports().difference(&before).count(),
            1,
            "reselecting restarts holdings"
        );
        close(&app, cx, "websocket_tour");
    });
}

#[gpui::test]
fn case_switch_rebuilds_card_and_closing_stops_the_chat_timer(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[("VIRTUAL_LIST_TOUR", "chat")]);
        let app = boot(cx);
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:virtual_list_tour"]
        );
        click(&app, cx, "virtual-list-tour-chat-stream");
        let before = trace.groups().len();
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        app.draw(cx);
        assert!(
            trace.groups()[before..]
                .iter()
                .any(|g| g.name == "virtual-list-splice"),
            "the stream timer must actually tick before testing cancellation"
        );
        // Cases have accessible names; activate the tab rather than a private case setter.
        let tabs = nodes(&app, cx);
        assert!(
            tabs.iter()
                .any(|(_, n)| n.role() == gpui::Role::TabList && n.label() == Some("Cases"))
        );
        activate_case(&app, cx, "large");
        assert!(
            app.visual(cx)
                .debug_bounds("virtual-list-tour-chat-stream")
                .is_none(),
            "case switch must replace the card"
        );
        group(
            trace,
            "tour-stop",
            tracing::Level::DEBUG,
            &[("tour", "virtual_list_tour"), ("reason", "case")],
        );
        group(
            trace,
            "tour-case",
            tracing::Level::INFO,
            &[("tour", "virtual_list_tour"), ("case", "large")],
        );
        let mark = trace.groups().len();
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        assert!(
            !trace.groups()[mark..]
                .iter()
                .any(|g| g.name == "virtual-list-splice"),
            "old case timer must stop"
        );
        close(&app, cx, "virtual_list_tour");
        group(
            trace,
            "tour-stop",
            tracing::Level::DEBUG,
            &[("tour", "virtual_list_tour"), ("reason", "close")],
        );
    });
}

#[gpui::test]
fn closing_a_streaming_page_stops_its_timer_even_when_the_view_is_kept(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[("VIRTUAL_LIST_TOUR", "chat")]);
        let app = boot(cx);
        click(&app, cx, "virtual-list-tour-chat-stream");
        let mark = trace.groups().len();
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert!(
            trace.groups()[mark..]
                .iter()
                .any(|g| g.name == "virtual-list-splice"),
            "timer must tick before close"
        );
        close(&app, cx, "virtual_list_tour");
        let mark = trace.groups().len();
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        assert!(
            !trace.groups()[mark..]
                .iter()
                .any(|g| g.name == "virtual-list-splice"),
            "kept card timer must stop on close"
        );
        group(
            trace,
            "tour-stop",
            tracing::Level::DEBUG,
            &[("tour", "virtual_list_tour"), ("reason", "close")],
        );
        open(&app, cx, "virtual_list_tour");
        let mark = trace.groups().len();
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert!(
            trace.groups()[mark..]
                .iter()
                .any(|g| g.name == "virtual-list-splice"),
            "selecting a kept card restarts its timer"
        );
        close(&app, cx, "virtual_list_tour");
    });
}

#[gpui::test]
fn quitting_stops_open_tour_holdings_with_quit_reason(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        open(&app, cx, "a11y_tour");
        app.visual(cx).dispatch_action(yard_shell::Quit);
        cx.run_until_parked();
        group(
            trace,
            "tour-stop",
            tracing::Level::DEBUG,
            &[("tour", "a11y_tour"), ("reason", "quit")],
        );
    });
}

#[gpui::test]
fn a_fixed_palette_waits_for_a_case_button_and_live_restores_the_reader(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        open(&app, cx, "windows_forced_colors_tour");
        assert!(cx.read(yard_ui::forced_colors::active_palette).is_none());
        activate_case(&app, cx, "aquatic");
        assert!(cx.read(yard_ui::forced_colors::active_palette).is_some());
        activate_case(&app, cx, "live");
        assert!(
            cx.read(yard_ui::forced_colors::active_palette).is_none(),
            "Live restores the unavailable headless system reader"
        );
        activate_case(&app, cx, "aquatic");
        close(&app, cx, "windows_forced_colors_tour");
        assert!(
            cx.read(yard_ui::forced_colors::active_palette).is_none(),
            "close releases a fixed palette"
        );
        open(&app, cx, "windows_forced_colors_tour");
        assert!(
            cx.read(yard_ui::forced_colors::active_palette).is_some(),
            "reopening resumes the selected fixed palette"
        );
        close(&app, cx, "windows_forced_colors_tour");
    });
}

#[gpui::test]
fn window_case_switch_keeps_the_new_bar_items_visible(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        open(&app, cx, "window_tour");
        for case in ["status-bar", "status-items", "title-bar"] {
            activate_case(&app, cx, case);
            let mut visual = app.visual(cx);
            for id in ["yard-item-title", "yard-item-ping"] {
                assert!(visual.debug_bounds(id).is_some(), "{case}: {id}");
            }
        }
    });
}

#[gpui::test]
fn tab_close_and_case_switch_clear_dock_indicators(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        open(&app, cx, "dock_taskbar_tour");
        click(&app, cx, "dock-taskbar-tour-badge-many");
        assert_eq!(app.dock_taskbar_backend().badge(), 120);
        activate_case(&app, cx, "progress");
        assert_eq!(app.dock_taskbar_backend().badge(), 0);
        click(&app, cx, "dock-taskbar-tour-progress-normal");
        assert_eq!(
            app.dock_taskbar_backend().progress(),
            yard_shell::TaskbarProgress::Normal(40)
        );
        close(&app, cx, "dock_taskbar_tour");
        assert_eq!(
            app.dock_taskbar_backend().progress(),
            yard_shell::TaskbarProgress::None
        );
        for switch in [false, true] {
            open(&app, cx, "dock_taskbar_tour");
            activate_case(&app, cx, "attention");
            click(&app, cx, "dock-taskbar-tour-attention-request");
            let mark = app.dock_taskbar_backend().operations().len();
            if switch {
                activate_case(&app, cx, "badge");
            } else {
                close(&app, cx, "dock_taskbar_tour");
            }
            cx.executor().advance_clock(Duration::from_secs(4));
            cx.run_until_parked();
            assert!(!app.dock_taskbar_backend().attention_active());
            assert!(
                !app.dock_taskbar_backend().operations()[mark..]
                    .contains(&yard_shell::DockTaskbarOp::RequestAttention)
            );
        }
    });
}

#[gpui::test]
fn closing_or_switching_http_page_drops_the_in_flight_response(cx: &mut TestAppContext) {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    capture_trace(|_| {
        for switch in [false, true] {
            let mut run = cx.new_app();
            run.executor().allow_parking();
            let cx = &mut run;
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let _env = Environment::new(&[("HTTP_TOUR", &url)]);
            let app = boot(cx);
            click_named(&app, cx, "Fetch");
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            let mut stream = loop {
                if let Ok((stream, _)) = listener.accept() {
                    break stream;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "tour must start the HTTP request"
                );
                cx.run_until_parked();
                std::thread::yield_now();
            };
            stream
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            let mut request = [0; 4096];
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            loop {
                match stream.read(&mut request) {
                    Ok(n) if n > 0 => break,
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) => {}
                    result => panic!("request was not sent: {result:?}"),
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "request bytes must reach the server"
                );
                cx.run_until_parked();
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\npartial")
                .unwrap();
            cx.run_until_parked();
            if switch {
                activate_case(&app, cx, "https://example.com/");
            } else {
                close(&app, cx, "http_tour");
            }
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            loop {
                match stream.read(&mut request) {
                    Ok(0) => break,
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::ConnectionReset
                                | std::io::ErrorKind::ConnectionAborted
                        ) =>
                    {
                        break;
                    }
                    _ => assert!(
                        std::time::Instant::now() < deadline,
                        "closed tab retained its HTTP request"
                    ),
                }
                cx.run_until_parked();
            }
        }
    });
}

#[gpui::test]
fn reopened_shortcut_and_awake_cards_resume_their_holdings(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        open(&app, cx, "global_shortcuts_tour");
        click(&app, cx, "global-shortcuts-tour-choice-1");
        click(&app, cx, "global-shortcuts-tour-register");
        let before = cx.read(|cx| {
            yard_shell::global_shortcuts_backend(cx)
                .unwrap()
                .active_chords()
        });
        assert_eq!(before.len(), 1);
        close(&app, cx, "global_shortcuts_tour");
        assert!(cx.read(|cx| {
            yard_shell::global_shortcuts_backend(cx)
                .unwrap()
                .active_chords()
                .is_empty()
        }));
        open(&app, cx, "global_shortcuts_tour");
        assert_eq!(
            cx.read(|cx| yard_shell::global_shortcuts_backend(cx)
                .unwrap()
                .active_chords()),
            before
        );
        close(&app, cx, "global_shortcuts_tour");
        open(&app, cx, "system_events_tour");
        activate_case(&app, cx, "keep-awake");
        click(&app, cx, "system-events-tour-keep-awake");
        assert_eq!(app.system_events_backend().keep_awake_active_count(), 1);
        close(&app, cx, "system_events_tour");
        assert_eq!(app.system_events_backend().keep_awake_active_count(), 0);
        open(&app, cx, "system_events_tour");
        assert_eq!(app.system_events_backend().keep_awake_active_count(), 1);
        close(&app, cx, "system_events_tour");
    });
}

#[gpui::test]
fn delayed_notification_is_cancelled_on_close_and_case_switch(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        open(&app, cx, "notification_tour");
        for switch in [false, true] {
            activate_case(&app, cx, "away");
            click_named(&app, cx, "Post in five seconds");
            if switch {
                activate_case(&app, cx, "simple");
            } else {
                close(&app, cx, "notification_tour");
            }
            cx.executor().advance_clock(Duration::from_secs(6));
            cx.run_until_parked();
            assert!(cx.shown_system_notifications().is_empty());
            if !switch {
                open(&app, cx, "notification_tour");
            }
        }
    });
}

#[gpui::test]
fn startup_pages_are_consumed_by_the_first_window(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[("CACHE_TOUR", "1")]);
        let app = boot(cx);
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:cache_tour"]
        );
        let pending =
            cx.update(|cx| yard_app::open_window(cx, yard::startup::application(), None, None));
        cx.run_until_parked();
        let later = futures::FutureExt::now_or_never(pending).expect("window open completed");
        later
            .update(cx, |_, window, cx| {
                assert!(yard_shell::open_pages(window, cx).is_empty())
            })
            .unwrap();
        app.visual(cx).update(|window, _| window.activate_window());
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:cache_tour"]
        );
    });
}

#[gpui::test]
fn closed_keyboard_layout_card_does_not_handle_its_shell_shortcut(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        open(&app, cx, "keyboard_layout_tour");
        #[cfg(target_os = "macos")]
        let key = "cmd-shift-z";
        #[cfg(not(target_os = "macos"))]
        let key = "ctrl-shift-z";
        yard_test::press_key(&mut app.visual(cx), key);
        let before = trace
            .groups()
            .iter()
            .filter(|group| group.name == "keyboard-layout-tour-action")
            .count();
        assert_eq!(before, 1);
        close(&app, cx, "keyboard_layout_tour");
        yard_test::press_key(&mut app.visual(cx), key);
        assert_eq!(
            trace
                .groups()
                .iter()
                .filter(|group| group.name == "keyboard-layout-tour-action")
                .count(),
            before
        );
        open(&app, cx, "keyboard_layout_tour");
        yard_test::press_key(&mut app.visual(cx), key);
        assert_eq!(
            trace
                .groups()
                .iter()
                .filter(|group| group.name == "keyboard-layout-tour-action")
                .count(),
            before + 1
        );
    });
}

#[gpui::test]
fn keyboard_navigation_uses_each_selected_case_without_a_variable(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        open(&app, cx, "keyboard_nav_tour");
        for case in ["controls", "modal", "composites", "controls"] {
            activate_case(&app, cx, case);
            assert!(
                app.visual(cx)
                    .debug_bounds("keyboard-nav-tour-card")
                    .is_some()
            );
            assert!(
                !nodes(&app, cx)
                    .iter()
                    .any(|(_, node)| node.label() == Some("Unknown or refused tour case"))
            );
            assert!(
                trace
                    .groups()
                    .iter()
                    .any(|group| group.name == "keyboard-nav-tour-init"
                        && group.fields.get("mode").map(String::as_str) == Some(case))
            );
        }
    });
}

#[gpui::test]
fn keyboard_navigation_case_tabs_override_the_startup_case(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[("KEYBOARD_NAV_TOUR", "controls")]);
        let app = boot(cx);
        for case in ["modal", "composites"] {
            let mark = trace.groups().len();
            activate_case(&app, cx, case);
            assert!(
                trace.groups()[mark..]
                    .iter()
                    .any(|group| group.name == "keyboard-nav-tour-init"
                        && group.fields.get("mode").map(String::as_str) == Some(case))
            );
        }
    });
}

#[gpui::test]
fn close_and_undo_cards_release_and_restore_the_edited_mark(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        let edited = |cx: &mut TestAppContext| {
            app.visual(cx)
                .update(|window, cx| yard_shell::is_window_edited(window, cx))
        };
        open(&app, cx, "close_tour");
        click_named(&app, cx, "Edit");
        assert!(edited(cx));
        close(&app, cx, "close_tour");
        assert!(!edited(cx));
        open(&app, cx, "close_tour");
        assert!(edited(cx), "resume must restore edited state");
        close(&app, cx, "close_tour");
        open(&app, cx, "undo_stack_tour");
        activate_case(&app, cx, "saved");
        click_named(&app, cx, "Add Item");
        assert!(edited(cx));
        close(&app, cx, "undo_stack_tour");
        assert!(!edited(cx), "closed saved document must be untracked");
        open(&app, cx, "undo_stack_tour");
        assert!(edited(cx), "retained dirty state must be tracked again");
        activate_case(&app, cx, "list");
        assert!(!edited(cx), "case switch must untrack the old document");
        assert!(
            !trace
                .lines()
                .iter()
                .any(|line| line.level == tracing::Level::ERROR)
        );
    });
}

#[gpui::test]
fn window_resume_preserves_hidden_items_and_non_bar_cases_leave_them_hidden(
    cx: &mut TestAppContext,
) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        open(&app, cx, "window_tour");
        activate_case(&app, cx, "status-bar");
        click_named(&app, cx, "hide status items");
        for case in [None, Some("toasts"), Some("prompts"), Some("modal-layer")] {
            if let Some(case) = case {
                activate_case(&app, cx, case);
            }
            close(&app, cx, "window_tour");
            open(&app, cx, "window_tour");
            for id in ["yard-item-title", "yard-item-ping"] {
                assert!(
                    app.visual(cx).debug_bounds(id).is_none(),
                    "resume {case:?}: {id}"
                );
            }
        }
        activate_case(&app, cx, "title-bar");
        activate_case(&app, cx, "status-bar");
        activate_case(&app, cx, "title-bar");
        let mark = trace.groups().len();
        click(&app, cx, "yard-item-ping");
        assert_eq!(
            trace.groups()[mark..]
                .iter()
                .filter(|group| group.name == "extension-action")
                .count(),
            1
        );
    });
}

#[gpui::test]
fn transition_palette_is_installed_for_startup_resume_and_steps(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[("WINDOWS_FORCED_COLORS_TOUR", "transition")]);
        let app = boot(cx);
        assert!(
            cx.read(yard_ui::forced_colors::active_palette).is_none(),
            "opening alone must not apply a palette"
        );
        click(&app, cx, "windows-forced-colors-tour-step-first");
        let first = cx
            .read(yard_ui::forced_colors::active_palette)
            .expect("first fixture");
        click(&app, cx, "windows-forced-colors-tour-step-second");
        let second = cx
            .read(yard_ui::forced_colors::active_palette)
            .expect("second fixture");
        assert_ne!(first, second);
        click(&app, cx, "windows-forced-colors-tour-step-duplicate");
        assert_eq!(
            cx.read(yard_ui::forced_colors::active_palette),
            Some(second)
        );
        close(&app, cx, "windows_forced_colors_tour");
        assert!(cx.read(yard_ui::forced_colors::active_palette).is_none());
        open(&app, cx, "windows_forced_colors_tour");
        assert_eq!(
            cx.read(yard_ui::forced_colors::active_palette),
            Some(second)
        );
        click(&app, cx, "windows-forced-colors-tour-step-off");
        assert!(cx.read(yard_ui::forced_colors::active_palette).is_none());
        click(&app, cx, "windows-forced-colors-tour-step-first");
        assert_eq!(cx.read(yard_ui::forced_colors::active_palette), Some(first));
        close(&app, cx, "windows_forced_colors_tour");
    });
}

#[gpui::test]
fn close_guard_is_shared_across_windows_and_tracks_the_current_case(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        assert!(
            !trace
                .groups()
                .iter()
                .any(|g| g.name == "close-guard-register"
                    && g.fields.get("extension").map(String::as_str) == Some("close_tour"))
        );
        open(&app, cx, "close_tour");
        activate_case(&app, cx, "cancel");
        let pending =
            cx.update(|cx| yard_app::open_window(cx, yard::startup::application(), None, None));
        cx.run_until_parked();
        let other = futures::FutureExt::now_or_never(pending).expect("window open completed");
        driver::open_page(other, cx, "close_tour");
        window_bars_support::draw(other, cx);
        app.visual(cx).simulate_close();
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 2, "cancel case must retain its window");
        close(&app, cx, "close_tour");
        open(&app, cx, "close_tour");
        app.visual(cx).simulate_close();
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 2, "resume restores the cancel guard");
        close(&app, cx, "close_tour");
        assert_eq!(
            trace
                .groups()
                .iter()
                .filter(|g| g.name == "close-guard-register"
                    && g.fields.get("extension").map(String::as_str) == Some("close_tour"))
                .count(),
            1
        );
        let mark = trace.groups().len();
        app.visual(cx).simulate_close();
        cx.run_until_parked();
        assert_eq!(
            cx.windows().len(),
            1,
            "stopping disables only that window's guard"
        );
        assert!(
            !trace.groups()[mark..]
                .iter()
                .any(|g| g.name == "close-tour-guard")
        );
        assert!(
            !trace
                .lines()
                .iter()
                .any(|line| line.level == tracing::Level::ERROR)
        );
    });
}

#[gpui::test]
fn tray_actions_and_activation_are_registered_once_across_windows(_cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let text = std::sync::Arc::new(window_bars_support::TextRecorder::default());
        let mut recorded = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            text.clone(),
        );
        let cx = &mut recorded;
        let _env = Environment::new(&[]);
        let app = boot(cx);
        open(&app, cx, "tray_tour");
        for _ in 0..2 {
            let pending =
                cx.update(|cx| yard_app::open_window(cx, yard::startup::application(), None, None));
            cx.run_until_parked();
            let other = futures::FutureExt::now_or_never(pending).expect("window open completed");
            driver::open_page(other, cx, "tray_tour");
            window_bars_support::draw(other, cx);
        }
        click_named(&app, cx, "Show tray");
        let mark = trace.groups().len();
        app.tray_backend().simulate_menu(&[0]);
        app.tray_backend().simulate_activate();
        cx.run_until_parked();
        app.draw(cx);
        assert!(
            text.lines
                .lock()
                .unwrap()
                .iter()
                .any(|label| label.contains("hello: 1") && label.contains("Activations: 1")),
            "shared tray counters"
        );
        assert_eq!(
            trace.groups()[mark..]
                .iter()
                .filter(|group| group.name == "tray-activate")
                .count(),
            1
        );
        assert!(
            !trace
                .lines()
                .iter()
                .any(|line| line.message == "replaced tray activation handler")
        );
    });
}

#[gpui::test]
fn window_options_uses_real_window_words_in_ui_and_traces(_cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let text = std::sync::Arc::new(window_bars_support::TextRecorder::default());
        let mut recorded = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            text.clone(),
        );
        let cx = &mut recorded;
        let _env = Environment::new(&[]);
        let app = boot(cx);
        open(&app, cx, "window_options_tour");
        assert!(
            text.lines
                .lock()
                .unwrap()
                .iter()
                .any(|label| label == "No tour window opened")
        );
        assert!(trace.group("window-options-tour-init").is_some());
        assert!(
            trace
                .lines()
                .iter()
                .any(|line| line.message == "placed the window options tour card")
        );
        close(&app, cx, "window_options_tour");
        // A fresh application exercises the public startup refusal path.
        let _bad = Environment::new(&[("WINDOW_OPTIONS_TOUR", "bad")]);
        let mut run = cx.new_app();
        let _app = boot(&mut run);
        assert!(
            trace
                .lines()
                .iter()
                .any(|line| line.message == "unknown window options tour case")
        );
    });
}

#[gpui::test]
fn unopened_close_tour_is_silent_on_startup_window_close_and_quit(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        for quit in [false, true] {
            let mut run = cx.new_app();
            let mark = trace.groups().len();
            let app = boot(&mut run);
            if quit {
                app.visual(&run).dispatch_action(yard_shell::Quit);
            } else {
                app.visual(&run).simulate_close();
            }
            run.run_until_parked();
            assert!(
                !trace.groups()[mark..]
                    .iter()
                    .any(|g| g.name == "close-tour-guard"
                        || (g.name == "close-guard-register"
                            && g.fields.get("extension").map(String::as_str)
                                == Some("close_tour")))
            );
        }
    });
}

#[gpui::test]
fn settings_themes_case_enters_its_lifecycle_span(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        open(&app, cx, "settings_tour");
        let mark = trace.groups().len();
        activate_case(&app, cx, "themes");
        assert!(
            trace.groups()[mark..]
                .iter()
                .any(|g| g.name == "settings-tour"
                    && g.fields.get("case").map(String::as_str) == Some("themes"))
        );
    });
}

struct CountingPalette(std::rc::Rc<std::cell::Cell<usize>>);
impl yard_ui::forced_colors::PaletteSource for CountingPalette {
    fn read_color(
        &mut self,
        _: yard_ui::forced_colors::SystemColorRole,
    ) -> Result<u32, &'static str> {
        self.0.set(self.0.get() + 1);
        Ok(0x00123456)
    }
}

#[gpui::test]
fn untouched_transition_open_and_resume_preserve_the_palette_reader(cx: &mut TestAppContext) {
    capture_trace(|_| {
        #[derive(Clone)]
        struct Reads(std::rc::Rc<std::cell::Cell<usize>>);
        impl gpui::Global for Reads {}
        fn install_probe(cx: &mut gpui::App, _: &Extension) {
            let reads = std::rc::Rc::new(std::cell::Cell::new(0));
            cx.set_global(Reads(reads.clone()));
            yard_ui::forced_colors::set_system_forced_colors_for_test(cx, CountingPalette(reads));
        }
        let _env = Environment::new(&[("WINDOWS_FORCED_COLORS_TOUR", "transition")]);
        let app = builder("en")
            .extension("palette_probe", install_probe)
            .boot(cx);
        let reads = cx.read(|cx| cx.global::<Reads>().0.clone());
        let deliver = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                yard_ui::set_system_a11y_preferences_for_test(
                    cx,
                    yard_ui::A11yPreferences {
                        high_contrast: Some(true),
                        ..Default::default()
                    },
                )
            })
        };
        deliver(cx);
        assert!(
            reads.get() >= 8,
            "opening transition replaced the palette reader"
        );
        close(&app, cx, "windows_forced_colors_tour");
        cx.update(|cx| {
            yard_ui::forced_colors::set_system_forced_colors_for_test(
                cx,
                CountingPalette(reads.clone()),
            )
        });
        let mark = reads.get();
        open(&app, cx, "windows_forced_colors_tour");
        deliver(cx);
        assert!(
            reads.get() >= mark + 8,
            "unapplied resume replaced the palette reader"
        );
        let mark = reads.get();
        click(&app, cx, "windows-forced-colors-tour-step-first");
        deliver(cx);
        assert_eq!(reads.get(), mark, "step button must install its fixture");
        close(&app, cx, "windows_forced_colors_tour");
    });
}
