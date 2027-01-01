use gpui::{App, TestAppContext};
use std::{cell::RefCell, rc::Rc};
use yard_log_capture::Trace;
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn shell_errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Error
        })
        .map(|record| record.message)
        .collect()
}

fn format_line(trace: &Trace, line: &yard_log_capture::TraceLine) -> String {
    let groups = trace.groups();
    let group_label = line
        .group
        .and_then(|id| groups.iter().find(|group| group.id == id))
        .map(|group| {
            let mut label = group.name.clone();
            for (k, v) in &group.fields {
                label.push_str(&format!(" {k}={}", v.trim_matches('"')));
            }
            label
        })
        .unwrap_or_else(|| "none".to_string());
    let mut out = format!("{group_label}: {}", line.level);
    if !line.message.is_empty() {
        out.push_str(&format!(" message={}", line.message.trim_matches('"')));
    }
    for (k, v) in &line.fields {
        out.push_str(&format!(" {k}={}", v.trim_matches('"')));
    }
    out
}

fn shell_lines(trace: &Trace) -> Vec<String> {
    trace
        .lines()
        .into_iter()
        .filter(|line| line.target.starts_with("yard_shell") && line.level != tracing::Level::TRACE)
        .map(|line| format_line(trace, &line))
        .collect()
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| test(cx, trace));
}

// `(extension, url)` for every handler call, so the order the URLs reach the
// extensions in can be checked.
type Received = Rc<RefCell<Vec<(String, String)>>>;

// The shell is given the product's URL scheme before any URL can arrive.
fn scheme(app: &TestAppContext) {
    app.update(|cx| {
        yard_ui::init(cx);
        shell::set_url_scheme(cx, "test");
    });
}

// `tour` and `guest` are loaded extensions; each records the URLs its
// handler gets.
fn extensions(app: &TestAppContext, received: &Received) -> Vec<shell::Extension> {
    let received = received.clone();
    app.update(move |cx| {
        ["tour", "guest"]
            .into_iter()
            .map(|name| {
                let host = shell::Extension::new(cx, name).unwrap();
                let received = received.clone();
                host.on_open_url(cx, move |url: &str, _: &mut App| {
                    received
                        .borrow_mut()
                        .push((name.to_string(), url.to_string()));
                });
                host
            })
            .collect()
    })
}

// A loaded extension, before or without an `on_open_url` handler.
fn extension(app: &TestAppContext, name: &str) -> shell::Extension {
    app.update(|cx| shell::Extension::new(cx, name).unwrap())
}

// The URLs the platform gives the application, as the startup passes them.
fn send_urls(app: &TestAppContext, urls: &[&str]) {
    let urls: Vec<String> = urls.iter().map(|url| url.to_string()).collect();
    app.update(|cx| shell::open_urls(cx, urls));
    app.run_until_parked();
}

// The startup's signal that every extension is loaded.
fn loaded(app: &TestAppContext) {
    app.update(shell::extensions_loaded);
    app.run_until_parked();
}

// A URL goes to the extension its host names, whole — path and query
// included — and another extension's handler is not called for it.
#[gpui::test]
fn a_url_reaches_the_extension_its_host_names_whole(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let app = cx.new_app();
        let received = Received::default();
        scheme(&app);
        let _extensions = extensions(&app, &received);
        loaded(&app);

        send_urls(&app, &["test://tour/hello?x=1", "test://guest/world?y=2"]);
        assert_eq!(
            received
                .borrow()
                .iter()
                .map(|(extension, url)| (extension.as_str(), url.as_str()))
                .collect::<Vec<_>>(),
            [
                ("tour", "test://tour/hello?x=1"),
                ("guest", "test://guest/world?y=2"),
            ],
            "the URL did not reach its extension's handler whole"
        );
        assert!(shell_errors(trace).is_empty(), "{:?}", shell_errors(trace));
    });
}

// A refused URL gets one `INFO` `refused {reason}` and nothing else: a URL
// of another scheme, a URL without a host, a URL whose host is not a loaded
// extension, a URL for an extension without a handler, and a URL that does
// not parse.
#[gpui::test]
fn each_refused_url_gets_one_refused_with_its_reason_and_nothing_else(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let app = cx.new_app();
        let received = Received::default();
        scheme(&app);
        let _extensions = extensions(&app, &received);
        let _quiet = extension(&app, "quiet");
        loaded(&app);

        for (url, reason) in [
            ("https://tour/hello", None),
            ("test:///hello", None),
            ("test://nobody/x", Some("no such extension")),
            ("test://quiet/x", None),
            ("not a url", None),
        ] {
            let mark = shell_lines(trace).len();
            send_urls(&app, &[url]);
            let lines = shell_lines(trace)[mark..].to_vec();
            let [line] = lines.as_slice() else {
                panic!("a refused URL gets `refused {{reason}}` and nothing else: {lines:#?}");
            };
            assert!(
                line.contains(": INFO") && line.contains("refused") && line.contains("reason="),
                "the refusal for {url} is not `INFO` `refused {{reason}}`: {line}"
            );
            if let Some(reason) = reason {
                assert!(
                    line.contains(reason),
                    "the reason for {url} is not {reason}: {line}"
                );
            }
        }
        assert!(
            received.borrow().is_empty(),
            "a refused URL reached a handler"
        );
        assert!(shell_errors(trace).is_empty(), "{:?}", shell_errors(trace));
    });
}

// `on_open_url` registers the handler once: a second registration is refused
// with an `ERROR`, and the first handler still gets the URLs.
#[gpui::test]
fn a_second_handler_registration_is_refused_and_the_first_still_runs(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let app = cx.new_app();
        scheme(&app);
        let host = extension(&app, "tour");
        let first = Rc::new(RefCell::new(Vec::<String>::new()));
        let second = Rc::new(RefCell::new(Vec::<String>::new()));
        app.update(|cx| {
            let got = first.clone();
            host.on_open_url(cx, move |url: &str, _: &mut App| {
                got.borrow_mut().push(url.to_string());
            });
            let got = second.clone();
            host.on_open_url(cx, move |url: &str, _: &mut App| {
                got.borrow_mut().push(url.to_string());
            });
        });
        assert_eq!(
            shell_errors(trace).len(),
            1,
            "the second registration was not refused with an ERROR: {:?}",
            shell_errors(trace)
        );

        loaded(&app);
        send_urls(&app, &["test://tour/hello?x=1"]);
        assert_eq!(
            first.borrow().clone(),
            ["test://tour/hello?x=1"],
            "the first handler did not get the URL"
        );
        assert!(
            second.borrow().is_empty(),
            "the refused second registration ran"
        );
        assert_eq!(shell_errors(trace).len(), 1, "{:?}", shell_errors(trace));
    });
}

// URLs given before `extensions_loaded` are kept — before the extension
// exists and after it does — and handed over in order once it is called.
#[gpui::test]
fn urls_given_before_extensions_loaded_are_kept_and_handed_over_in_order(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let app = cx.new_app();
        let received = Received::default();
        scheme(&app);
        let mark = shell_lines(trace).len();
        send_urls(&app, &["test://tour/first"]);
        assert!(
            received.borrow().is_empty(),
            "a URL given before the extensions were loaded was not kept"
        );
        assert!(
            !shell_lines(trace)[mark..]
                .iter()
                .any(|line| line.contains("refused")),
            "a kept URL was refused before `extensions_loaded`"
        );

        let _extensions = extensions(&app, &received);
        send_urls(&app, &["test://guest/second", "test://tour/third"]);
        assert!(
            received.borrow().is_empty(),
            "a URL given before `extensions_loaded` was not kept"
        );

        loaded(&app);
        assert_eq!(
            received
                .borrow()
                .iter()
                .map(|(extension, url)| (extension.as_str(), url.as_str()))
                .collect::<Vec<_>>(),
            [
                ("tour", "test://tour/first"),
                ("guest", "test://guest/second"),
                ("tour", "test://tour/third"),
            ],
            "the kept URLs were not handed over in order"
        );
        assert!(shell_errors(trace).is_empty(), "{:?}", shell_errors(trace));
    });
}
