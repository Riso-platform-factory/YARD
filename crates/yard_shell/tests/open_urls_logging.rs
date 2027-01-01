use gpui::{App, TestAppContext};
use std::{cell::RefCell, collections::BTreeMap, fmt::Write as _, rc::Rc};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

const PROBE: &str = "open_urls_probe";

fn format_group(group: &TraceGroup) -> String {
    let mut text = group.name.clone();
    for (key, value) in &group.fields {
        write!(text, " {key}={}", value.trim_matches('"')).unwrap();
    }
    text
}

fn ancestor_stack(by_id: &BTreeMap<u64, &TraceGroup>, id: Option<u64>) -> Vec<String> {
    let mut stack = Vec::new();
    let mut cur = id;
    while let Some(gid) = cur {
        let Some(group) = by_id.get(&gid) else {
            break;
        };
        stack.push(format_group(group));
        cur = group.parent;
    }
    stack.reverse();
    stack
}

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Error
        })
        .map(|record| record.message)
        .collect()
}

struct Marks {
    groups: usize,
    lines: usize,
    records: usize,
}

impl Marks {
    fn now(trace: &Trace) -> Self {
        Self {
            groups: trace.groups().len(),
            lines: trace.lines().len(),
            records: trace.records().len(),
        }
    }
}

fn events_since(trace: &Trace, marks: &Marks) -> Vec<(Vec<String>, String)> {
    let all_groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = all_groups.iter().map(|g| (g.id, g)).collect();
    let mut merged = Vec::new();
    for line in &trace.lines()[marks.lines..] {
        if !(line.target.starts_with("yard_shell") || line.target == PROBE)
            || line.level == tracing::Level::TRACE
        {
            continue;
        }
        let stack = ancestor_stack(&by_id, line.group);
        let group = stack.last().map(String::as_str).unwrap_or("none");
        let mut text = format!("{group}: {}", line.level);
        if !line.message.is_empty() {
            write!(text, " message={}", line.message).unwrap();
        }
        for (key, value) in &line.fields {
            write!(text, " {key}={}", value.trim_matches('"')).unwrap();
        }
        merged.push((line.order, (stack, text)));
    }
    for record in &trace.records()[marks.records..] {
        if !record.target.starts_with("yard_shell") || record.level == log::Level::Trace {
            continue;
        }
        let level = match record.level {
            log::Level::Error => tracing::Level::ERROR,
            log::Level::Warn => tracing::Level::WARN,
            log::Level::Info => tracing::Level::INFO,
            log::Level::Debug => tracing::Level::DEBUG,
            log::Level::Trace => tracing::Level::TRACE,
        };
        let stack = ancestor_stack(&by_id, record.group);
        let group = stack.last().map(String::as_str).unwrap_or("none");
        let text = format!("{group}: {level} message={}", record.message);
        merged.push((record.order, (stack, text)));
    }
    merged.sort_by_key(|(order, _)| *order);
    merged.into_iter().map(|(_, item)| item).collect()
}

fn stacks_since(trace: &Trace, from: usize) -> Vec<Vec<String>> {
    let all_groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = all_groups.iter().map(|g| (g.id, g)).collect();
    all_groups[from..]
        .iter()
        .filter(|group| group.target.starts_with("yard_shell"))
        .map(|group| ancestor_stack(&by_id, Some(group.id)))
        .collect()
}

// `(extension, url)` for every handler call, so the order the URLs reach the
// extensions in can be checked.
type Received = Rc<RefCell<Vec<(String, String)>>>;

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

// A `url-open{scheme, host}` group opened immediately inside `urls-open{count}`.
fn url_open_in(stack: &[String], count: usize, scheme: &str, host: &str) -> bool {
    stack.windows(2).any(|pair| {
        pair[0].starts_with("urls-open")
            && pair[0].contains(&format!("count={count}"))
            && pair[1].starts_with("url-open")
            && pair[1].contains(&format!("scheme={scheme}"))
            && host_is(&pair[1], host)
    })
}

// The group names `host`, or, when `host` is empty, no host at all.
fn host_is(label: &str, host: &str) -> bool {
    if host.is_empty() {
        !label.contains("host=")
    } else {
        label.contains(&format!("host={host}"))
    }
}

// The event was recorded while `url-open{scheme, host}` was entered.
fn in_url_open(stack: &[String], scheme: &str, host: &str) -> bool {
    stack.iter().any(|label| {
        label.starts_with("url-open")
            && label.contains(&format!("scheme={scheme}"))
            && host_is(label, host)
    })
}

// `debug` `handled` in `url-open`, after the handler's own work there.
fn handled_after_work(events: &[(Vec<String>, String)], scheme: &str, host: &str) -> bool {
    let work = events.iter().position(|(stack, line)| {
        in_url_open(stack, scheme, host) && line.contains(&format!("{host} handler ran"))
    });
    let handled = events.iter().position(|(stack, line)| {
        in_url_open(stack, scheme, host) && line.contains("DEBUG") && line.contains("handled")
    });
    matches!((work, handled), (Some(work), Some(handled)) if work < handled)
}

// `INFO` `refused {reason}` inside `url-open{scheme, host}`.
fn refused(events: &[(Vec<String>, String)], scheme: &str, host: &str, reason: &str) -> bool {
    events.iter().any(|(stack, line)| {
        in_url_open(stack, scheme, host)
            && line.contains(": INFO")
            && line.contains("refused")
            && line.contains(reason)
    })
}

// The contract's logging for a URL's trip through the shell. `urls-open{count}`
// holds a `url-open{scheme, host}` per URL; a URL given early is `kept until
// extensions load` there, and they are `handed over {count}` in order;
// `handled` is in `url-open`, around the handler's own work; a refusal is an
// `INFO` `refused {reason}`; and no line holds a URL's path or query.
#[gpui::test]
fn open_urls_logging_covers_the_contract_rows(cx: &mut TestAppContext) {
    let received = Received::default();
    yard_log_capture::capture_logs(|trace| {
        let app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            shell::set_url_scheme(cx, "test");
        });
        let got = received.clone();
        let _extensions = app.update(move |cx| {
            ["tour", "guest"]
                .into_iter()
                .map(|name| {
                    let host = shell::Extension::new(cx, name).unwrap();
                    let got = got.clone();
                    host.on_open_url(cx, move |url: &str, _: &mut App| {
                        // The handler's own work, inside `url-open`.
                        tracing::debug!(target: PROBE, "{} handler ran", name);
                        got.borrow_mut().push((name.to_string(), url.to_string()));
                    });
                    host
                })
                .collect::<Vec<shell::Extension>>()
        });

        // Two URLs arrive before `extensions_loaded`: one `urls-open{count}`
        // group holds a `url-open{scheme, host}` group for each, where the
        // URL is `kept until extensions load`.
        let marks = Marks::now(trace);
        send_urls(
            &app,
            &[
                "test://tour/hello?token=secret",
                "test://guest/world?qq=zz9",
            ],
        );
        let stacks = stacks_since(trace, marks.groups);
        for host in ["tour", "guest"] {
            assert!(
                stacks
                    .iter()
                    .any(|stack| url_open_in(stack, 2, "test", host)),
                "no `url-open{{scheme=test host={host}}}` inside `urls-open{{count=2}}`: {stacks:#?}"
            );
        }
        let events = events_since(trace, &marks);
        for host in ["tour", "guest"] {
            assert!(
                events.iter().any(|(stack, line)| {
                    line.contains("DEBUG")
                        && line.contains("kept until extensions load")
                        && in_url_open(stack, "test", host)
                }),
                "no `kept until extensions load` inside `url-open{{scheme=test host={host}}}`: {events:#?}"
            );
        }
        assert!(
            received.borrow().is_empty(),
            "a URL given before `extensions_loaded` was not kept"
        );

        // At `extensions_loaded` they are handed over in order, and each is
        // `handled` in its `url-open`, around the handler's own work.
        let marks = Marks::now(trace);
        loaded(&app);
        let events = events_since(trace, &marks);
        let lines: Vec<_> = events.iter().map(|(_, line)| line).collect();
        assert!(
            lines.iter().any(|line| {
                line.contains("DEBUG") && line.contains("handed over") && line.contains("count=2")
            }),
            "missing `handed over {{count=2}}`: {lines:#?}"
        );
        assert_eq!(
            received
                .borrow()
                .iter()
                .map(|(extension, url)| (extension.as_str(), url.as_str()))
                .collect::<Vec<_>>(),
            [
                ("tour", "test://tour/hello?token=secret"),
                ("guest", "test://guest/world?qq=zz9"),
            ],
            "the kept URLs were not handed over in order"
        );
        for host in ["tour", "guest"] {
            assert!(
                handled_after_work(&events, "test", host),
                "missing `handled` around the handler's own work inside `url-open{{scheme=test host={host}}}`: {events:#?}"
            );
        }

        // After they are loaded, a batch routes at once: the URL whose host
        // names a loaded extension is `handled`; another scheme and a host
        // that is not a loaded extension are `refused {reason}`, each under
        // its `url-open{scheme, host}`.
        let marks = Marks::now(trace);
        send_urls(
            &app,
            &[
                "test://tour/again?token=secret",
                "https://tour/mixed?token=secret",
                "test://secret-token/y?token=secret",
            ],
        );
        let stacks = stacks_since(trace, marks.groups);
        // A host that names no extension is left out of the group.
        for (scheme, host) in [("test", "tour"), ("https", "tour"), ("test", "")] {
            assert!(
                stacks
                    .iter()
                    .any(|stack| url_open_in(stack, 3, scheme, host)),
                "no `url-open{{scheme={scheme} host={host}}}` inside `urls-open{{count=3}}`: {stacks:#?}"
            );
        }
        let events = events_since(trace, &marks);
        assert!(
            events.iter().any(|(stack, line)| {
                line.contains("DEBUG")
                    && line.contains("handled")
                    && in_url_open(stack, "test", "tour")
            }),
            "missing `handled` inside `url-open{{scheme=test host=tour}}`: {events:#?}"
        );
        for (scheme, host, reason) in [
            ("https", "tour", "reason="),
            ("test", "", "reason=no such extension"),
        ] {
            assert!(
                refused(&events, scheme, host, reason),
                "missing `INFO` `refused {{{reason}}}` inside `url-open{{scheme={scheme} host={host}}}`: {events:#?}"
            );
        }
        assert_eq!(
            received
                .borrow()
                .iter()
                .map(|(extension, url)| (extension.as_str(), url.as_str()))
                .collect::<Vec<_>>(),
            [
                ("tour", "test://tour/hello?token=secret"),
                ("guest", "test://guest/world?qq=zz9"),
                ("tour", "test://tour/again?token=secret"),
            ],
            "a refused URL reached a handler"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));

        // Privacy: the logs name the scheme and the host only, never the path or
        // the query.
        trace.assert_absent(
            &[
                "hello",
                "world",
                "again",
                "mixed",
                "token",
                "secret",
                "qq",
                "zz9",
                "secret-token",
            ],
            "url-open logs leaked URL path or query",
        );
    });
}
