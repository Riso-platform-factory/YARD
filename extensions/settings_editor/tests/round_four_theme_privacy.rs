#![cfg(feature = "dev")]

#[path = "support/contracts.rs"]
mod support;
use gpui::TestAppContext;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use support::Fixture;

type Lines = Arc<Mutex<Vec<String>>>;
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
    fn log(&self, r: &log::Record<'_>) {
        DIAGNOSTICS
            .lock()
            .unwrap()
            .push(format!("{}: {}", r.level(), r.args()));
        // Keep diagnostics separate: tracing's `log` feature can send events
        // here, so forwarding a record into tracing would recurse.
    }
    fn flush(&self) {}
}
#[derive(Clone, Default)]
struct Trace {
    lines: Lines,
    next: Arc<AtomicU64>,
}
struct Fields<'a>(&'a mut Vec<String>);
impl tracing::field::Visit for Fields<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, v: &dyn std::fmt::Debug) {
        self.0.push(format!("{field}={v:?}"));
    }
}
impl tracing::Subscriber for Trace {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, a: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        a.record(&mut Fields(&mut self.lines.lock().unwrap()));
        tracing::span::Id::from_u64(self.next.fetch_add(1, Ordering::Relaxed) + 1)
    }
    fn record(&self, _: &tracing::span::Id, v: &tracing::span::Record<'_>) {
        v.record(&mut Fields(&mut self.lines.lock().unwrap()));
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, e: &tracing::Event<'_>) {
        let mut fields = Vec::new();
        e.record(&mut Fields(&mut fields));
        self.lines
            .lock()
            .unwrap()
            .push(format!("{} {}", e.metadata().level(), fields.join(" ")));
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

// This binary alone installs the logger; every iteration uses a scoped trace.
#[gpui::test]
fn real_theme_map_warnings_name_keys_but_never_values_over_twenty_runs(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for run in 0..20 {
        for (key, warning) in [
            ("unknown.theme.token", "invalid color customization"),
            ("[unknown.theme.token]", "color customization scope"),
        ] {
            let mut app = cx.new_app();
            let trace = Trace::default();
            tracing::subscriber::with_default(trace.clone(), || {
                let mut f = Fixture::with(&mut app, "{}", |cx| {
                    yard_ui::apply_theme_setting(cx);
                    yard_ui::describe_theme_settings(cx);
                });
                f.open();
                f.click("settings-nav:appearance");
                f.search("color_customizations");
                DIAGNOSTICS.lock().unwrap().clear();
                trace.lines.lock().unwrap().clear();
                // This real theme schema has homogeneous suggested keys and must
                // remain editable while the narrower map exception is repaired.
                f.focus("add:theme.color_customizations");
                f.visual.simulate_keystrokes("enter");
                f.draw();
                f.edit_with_keyboard("new-key:theme.color_customizations", key);
                f.edit_with_keyboard("new-value:theme.color_customizations", "not-a-color");
                f.focus("confirm-add:theme.color_customizations");
                f.visual.simulate_keystrokes("enter");
                f.draw();
                assert_eq!(
                    f.json()["theme"]["color_customizations"][key],
                    "not-a-color",
                    "exercise a successful Settings write"
                );
                let published = f
                    .visual
                    .update(|_, cx| yard_settings::saved_section(cx, "theme").unwrap());
                assert_eq!(published, f.json()["theme"]);
            });
            let diagnostics = DIAGNOSTICS.lock().unwrap().join("\n");
            let trace = trace.lines.lock().unwrap().join("\n");
            // The theme parser emits diagnostic WARNs, not tracing events.
            // Check their content without manufacturing a matching trace event.
            if !diagnostics
                .lines()
                .any(|line| line.contains("WARN") && line.contains(warning) && line.contains(key))
            {
                failures.push(format!(
                    "run {run}: diagnostic warning must name {key}: {warning}"
                ));
            }
            assert!(!trace.is_empty(), "capture the real Settings change trace");
            for (channel, lines) in [("diagnostic", diagnostics), ("trace", trace)] {
                if lines.contains("not-a-color") {
                    failures.push(format!("run {run} {channel}: theme value leaked"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
