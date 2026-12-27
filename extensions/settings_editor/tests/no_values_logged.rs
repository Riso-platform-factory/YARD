#[path = "support/contracts.rs"]
mod support;
use gpui::TestAppContext;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use support::Fixture;

static DIAGNOSTICS: Mutex<Vec<String>> = Mutex::new(Vec::new());
#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;
impl log::Log for Diagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS
            .lock()
            .unwrap()
            .push(format!("{}: {}", record.target(), record.args()));
    }
    fn flush(&self) {}
}
#[derive(Clone, Default)]
struct Trace {
    lines: Arc<Mutex<Vec<String>>>,
    unexpected: Arc<Mutex<Vec<String>>>,
    next: Arc<AtomicU64>,
    search_match_events: Arc<AtomicU64>,
}
#[derive(Default)]
struct Fields(Vec<String>);
fn allowed_spans(target: &str) -> Option<&'static [&'static str]> {
    if target.starts_with("settings_editor") {
        Some(&[
            "settings-editor-open",
            "settings-editor-change",
            "settings-page-select",
        ])
    } else if target.starts_with("yard_ui::text_input") {
        Some(&[
            "text-input-keys",
            "text-input-set-value",
            "text-field-limit",
        ])
    } else if target.starts_with("yard_ui::toast_layer") {
        Some(&["toast-enqueue", "toast-hide", "toast-show", "toast-action"])
    } else if target.starts_with("yard_ui::feedback") {
        Some(&[])
    } else {
        None
    }
}
impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push(format!("{}={value:?}", field.name()));
    }
}
impl tracing::Subscriber for Trace {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, attrs: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let meta = attrs.metadata();
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        self.lines.lock().unwrap().push(format!(
            "{} {} {:?}",
            meta.target(),
            meta.name(),
            fields.0
        ));
        if allowed_spans(meta.target()).is_some_and(|names| !names.contains(&meta.name())) {
            self.unexpected.lock().unwrap().push(meta.name().into());
        }
        tracing::span::Id::from_u64(self.next.fetch_add(1, Ordering::Relaxed) + 1)
    }
    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        self.lines.lock().unwrap().extend(fields.0);
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let target = event.metadata().target();
        if target.starts_with("settings_editor")
            && fields
                .0
                .iter()
                .any(|field| field == "message=settings-search-matches")
        {
            assert_eq!(*event.metadata().level(), tracing::Level::TRACE);
            let mut names: Vec<_> = event.metadata().fields().iter().map(|f| f.name()).collect();
            names.sort_unstable();
            assert_eq!(
                names,
                ["count", "message"],
                "search logging carries only a count, never query or values"
            );
            assert_eq!(fields.0.len(), 2, "only the message and count are recorded");
            assert!(
                fields.0.iter().any(|field| field
                    .strip_prefix("count=")
                    .is_some_and(|count| count.parse::<u64>().is_ok())),
                "match count must be numeric: {:?}",
                fields.0
            );
            self.search_match_events.fetch_add(1, Ordering::Relaxed);
        }
        let allowed: Option<&[&str]> = if target.starts_with("settings_editor") {
            Some(&[
                "opened",
                "refused",
                "structured commit completed",
                "settings-search-matches",
            ])
        } else if target.starts_with("yard_ui::text_input") {
            Some(&[
                "binding text input key",
                "set",
                "text changed",
                "limited text input",
                "cut",
                "text confirmed",
                "copied",
                "pasted",
                "starting pointer selection",
                "extending pointer selection",
            ])
        } else if target.starts_with("yard_ui::toast_layer") {
            Some(&[
                "dropped oldest waiting toast",
                "timer started",
                "timer paused",
                "timer resumed",
                "rendering toast layer",
            ])
        } else if target.starts_with("yard_ui::feedback") {
            Some(&[])
        } else {
            None
        };
        if allowed.is_some_and(|messages| {
            !fields.0.iter().any(|field| {
                messages
                    .iter()
                    .any(|message| field == &format!("message={message}"))
            })
        }) {
            self.unexpected.lock().unwrap().extend(fields.0.clone());
        }
        self.lines
            .lock()
            .unwrap()
            .push(format!("{} {:?}", event.metadata().target(), fields.0));
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

// One test per binary; install the logger once and use one scoped subscriber.
#[gpui::test]
fn settings_inputs_and_announcements_add_no_logging_or_private_text_over_twenty_runs(
    cx: &mut TestAppContext,
) {
    let mut leaks = Vec::new();
    for _ in 0..20 {
        let mut app = cx.new_app();
        let trace = Trace::default();
        DIAGNOSTICS.lock().unwrap().clear();
        let mut announcements = Vec::new();
        tracing::subscriber::with_default(trace.clone(), || {
            let mut f = Fixture::new(
                &mut app,
                r##"{"sample":{"greeting":"SAVED_PRIVATE_6c9","colours":{"PRIVATE_CUSTOMER_NAME":"#123456"},"switches":{"PRIVATE_BOOL_TRUE_4a1":true,"PRIVATE_BOOL_FALSE_b27":false}}}"##,
            );
            f.open();
            f.search("INPUT_PRIVATE_8e1");
            let before_redraw = trace.search_match_events.load(Ordering::Relaxed);
            f.visual.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            assert!(
                trace.search_match_events.load(Ordering::Relaxed) - before_redraw <= 1,
                "one unchanged-query redraw computes matches at most once"
            );
            f.search("");
            f.click("settings-nav:app:sample");
            f.edit_with_keyboard("item:sample.folders:0", "STRUCTURED_PRIVATE_94e");
            f.edit_with_keyboard(
                "value:sample.colours:PRIVATE_CUSTOMER_NAME",
                "PRIVATE_VALUE_47c",
            );
            assert_eq!(f.json()["sample"]["folders"][0], "STRUCTURED_PRIVATE_94e");
            assert_eq!(
                f.json()["sample"]["colours"]["PRIVATE_CUSTOMER_NAME"],
                "PRIVATE_VALUE_47c"
            );
            f.edit("field:sample.greeting", "TYPED_PRIVATE_2a7");
            f.edit("field:sample.greeting", "REFUSED_PRIVATE_31a");
            let tree = f
                .visual
                .update(|w, cx| yard_shell::debug_feedback_a11y_snapshot(w, cx));
            announcements.extend(
                tree.nodes
                    .iter()
                    .filter(|(_, n)| n.live().is_some())
                    .filter_map(|(_, n)| n.label().or(n.value()))
                    .map(str::to_owned),
            );
            f.click("TOAST-DISMISS");
            f.click("reset:sample.greeting");
            let tree = f
                .visual
                .update(|w, cx| yard_shell::debug_feedback_a11y_snapshot(w, cx));
            announcements.extend(
                tree.nodes
                    .iter()
                    .filter(|(_, n)| n.live().is_some())
                    .filter_map(|(_, n)| n.label().or(n.value()))
                    .map(str::to_owned),
            );
            let mut repair_app = app.new_app();
            let mut repair = Fixture::new(
                &mut repair_app,
                r#"{"sample":{"folders":42,"greeting":"REPAIR_PRIVATE_7f2"}}"#,
            );
            repair.open();
            repair.click("settings-nav:app:sample");
            repair.click("repair-section:sample");
            repair.click("repair-confirm");
            let tree = repair
                .visual
                .update(|w, cx| yard_shell::debug_feedback_a11y_snapshot(w, cx));
            announcements.extend(
                tree.nodes
                    .iter()
                    .filter(|(_, n)| n.live().is_some())
                    .filter_map(|(_, n)| n.label().or(n.value()))
                    .map(str::to_owned),
            );
        });
        assert!(
            announcements.len() >= 3,
            "exercise actual announcements before checking their privacy"
        );
        let lines = format!(
            "{:?} {:?}",
            trace.lines.lock().unwrap(),
            DIAGNOSTICS.lock().unwrap()
        );
        assert!(
            lines.contains("structured commit completed"),
            "structured write exercises its allowed message"
        );
        assert!(
            trace.search_match_events.load(Ordering::Relaxed) > 0,
            "exercise the count-only TRACE search event before checking privacy"
        );
        for private in [
            "STRUCTURED_PRIVATE_94e",
            "PRIVATE_VALUE_47c",
            "SAVED_PRIVATE_6c9",
            "INPUT_PRIVATE_8e1",
            "TYPED_PRIVATE_2a7",
            "REPAIR_PRIVATE_7f2",
            "REFUSED_PRIVATE_31a",
            "PRIVATE_CUSTOMER_NAME",
            "PRIVATE_BOOL_TRUE_4a1",
            "PRIVATE_BOOL_FALSE_b27",
        ]
        .into_iter()
        .chain(announcements.iter().map(String::as_str))
        {
            if lines.contains(private) {
                leaks.push(private.to_owned());
            }
        }
        assert!(
            trace.unexpected.lock().unwrap().is_empty(),
            "only approved Settings groups and events are logged"
        );
        assert!(
            !DIAGNOSTICS
                .lock()
                .unwrap()
                .iter()
                .any(|s| s.starts_with("settings_editor")),
            "no new diagnostic logging"
        );
    }
    assert!(
        leaks.is_empty(),
        "private text reached log lines over twenty runs: {leaks:?}"
    );
}
