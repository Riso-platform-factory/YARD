use gpui::{AnyWindowHandle, Bounds, TestAppContext, WindowBounds, point, px, size};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

const ALL_PAGES: &[(&str, &str)] = &[
    ("text", "TAB-text"),
    ("icon", "TAB-icon"),
    ("button", "TAB-button"),
    ("divider", "TAB-divider"),
    ("modal", "TAB-modal"),
    ("list", "TAB-list"),
    ("text-input", "TAB-text-input"),
    ("scroll", "TAB-scroll"),
    ("key-hint", "TAB-key-hint"),
    ("tooltip", "TAB-tooltip"),
    ("window-controls", "TAB-window-controls"),
    ("checkbox", "TAB-checkbox"),
    ("radio-group", "TAB-radio-group"),
    ("toggle-button-group", "TAB-toggle-button-group"),
    ("switch", "TAB-switch"),
    ("slider", "TAB-slider"),
    ("number-field", "TAB-number-field"),
    ("text-field", "TAB-text-field"),
    ("text-area", "TAB-text-area"),
    ("dropdown", "TAB-dropdown"),
    ("menu", "TAB-menu"),
    ("popover", "TAB-popover"),
    ("toast", "TAB-toast"),
    ("card", "TAB-card"),
];

fn tab_selector_for(page: &str) -> Option<&'static str> {
    ALL_PAGES
        .iter()
        .find_map(|&(name, tab)| (name == page).then_some(tab))
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, String>,
    entered: Vec<u64>,
    lines: Vec<String>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

#[derive(Default)]
struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        use std::fmt::Write;
        write!(self.0, " {}={value}", field.name()).unwrap();
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        write!(self.0, " {}={value:?}", field.name()).unwrap();
    }
}

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut captured = self.0.lock().unwrap();
        let id = captured.spans.len() as u64 + 1;
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        captured
            .spans
            .insert(id, format!("{}{}", attributes.metadata().name(), fields.0));
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if !event.metadata().target().starts_with("ui_gallery") {
            return;
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = self.0.lock().unwrap();
        let group = captured
            .entered
            .last()
            .map(|id| captured.spans[id].as_str())
            .unwrap_or("none");
        let line = format!("{group}: {}{}", event.metadata().level(), fields.0);
        captured.lines.push(line);
    }

    fn enter(&self, id: &tracing::span::Id) {
        self.0.lock().unwrap().entered.push(id.into_u64());
    }

    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(id.into_u64()));
    }
}

static DIAGNOSTICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("ui_gallery")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            DIAGNOSTICS
                .lock()
                .unwrap()
                .push(format!("{} {}", record.level(), record.args()));
        }
    }

    fn flush(&self) {}
}

fn run_child(case: Option<&str>) {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "gallery_builds_its_pages_and_logs_per_case",
            "--nocapture",
        ])
        .env("UI_GALLERY_TEST_CHILD", case.unwrap_or("unset"));
    match case {
        Some(value) => {
            command.env("UI_GALLERY", value);
        }
        None => {
            command.env_remove("UI_GALLERY");
        }
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "child {case:?} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[gpui::test]
fn gallery_builds_its_pages_and_logs_per_case(cx: &mut TestAppContext) {
    let Ok(mode) = std::env::var("UI_GALLERY_TEST_CHILD") else {
        run_child(None);
        run_child(Some(""));
        run_child(Some("all"));
        run_child(Some("text"));
        run_child(Some("window-controls"));
        run_child(Some("checkbox"));
        run_child(Some("text-area"));
        run_child(Some("card"));
        run_child(Some("unknown"));
        return;
    };

    cx.update(yard_ui::init);

    let trace = Trace::default();
    let mut missing_tabs = Vec::new();
    let mut unexpected_tab_bar = false;
    tracing::subscriber::with_default(trace.clone(), || {
        cx.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "ui_gallery").unwrap();
            ui_gallery::init(cx, &ext);
        });
        let options = gpui::WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(3600.), px(1200.)),
            ))),
            ..gpui::WindowOptions::default()
        };
        let window = {
            let __yard_open = cx.update(|cx| cx.open_window(options, yard_shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            cx.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            cx.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        let handle = AnyWindowHandle::from(window);
        handle
            .update(cx, |_, window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            })
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(handle, cx);
        if mode == "all" {
            for &(page, selector) in ALL_PAGES {
                let Some(bounds) = visual.debug_bounds(selector) else {
                    missing_tabs.push(selector);
                    continue;
                };
                if page != "text" {
                    visual.simulate_click(bounds.center(), Default::default());
                    handle
                        .update(&mut visual, |_, window, cx| {
                            window.refresh();
                            let _ = window.draw(cx);
                        })
                        .unwrap();
                }
            }
        } else if let Some(selector) = tab_selector_for(&mode)
            && (visual.debug_bounds(selector).is_some()
                || visual.debug_bounds("TAB-text").is_some())
        {
            unexpected_tab_bar = true;
        }
    });

    let captured = trace.0.lock().unwrap();
    let diagnostics = DIAGNOSTICS.lock().unwrap();
    match mode.as_str() {
        "unset" | "" => {
            assert!(
                !captured
                    .spans
                    .values()
                    .any(|span| span.starts_with("gallery-build")),
                "unexpected gallery-build span: {:?}",
                captured.spans
            );
            assert!(
                captured.lines.is_empty(),
                "unexpected lines: {:?}",
                captured.lines
            );
            assert!(
                diagnostics.is_empty(),
                "unexpected diagnostics: {diagnostics:?}"
            );
        }
        "all" => {
            assert!(
                missing_tabs.is_empty(),
                "missing gallery tabs in UI_GALLERY=all: {missing_tabs:?}"
            );
            let expected_span = format!("gallery-build pages={}", ALL_PAGES.len());
            assert!(
                captured.spans.values().any(|span| span == &expected_span),
                "expected {expected_span}, got {:?}",
                captured.spans
            );
            let build_lines: Vec<_> = captured
                .lines
                .iter()
                .filter(|line| !line.contains(": TRACE "))
                .cloned()
                .collect();
            let expected_build_lines: Vec<_> = ALL_PAGES
                .iter()
                .map(|(page, _)| format!("{expected_span}: DEBUG message=page placed page={page}"))
                .collect();
            assert_eq!(
                build_lines, expected_build_lines,
                "unexpected non-trace lines: {:?}",
                captured.lines
            );
            for (name, _) in ALL_PAGES {
                let page = format!("page={name}");
                assert!(
                    captured
                        .lines
                        .iter()
                        .any(|line| line.contains(": TRACE") && line.contains(&page)),
                    "expected {page} render trace in {:?}",
                    captured.lines
                );
            }
            assert!(
                diagnostics.is_empty(),
                "unexpected diagnostics: {diagnostics:?}"
            );
        }
        "unknown" => {
            assert!(
                !captured
                    .spans
                    .values()
                    .any(|span| span.starts_with("gallery-build")),
                "unexpected gallery-build span: {:?}",
                captured.spans
            );
            assert!(
                captured.lines.is_empty(),
                "unexpected lines: {:?}",
                captured.lines
            );
            assert_eq!(
                diagnostics.len(),
                1,
                "expected one warning: {diagnostics:?}"
            );
            assert!(
                diagnostics[0].starts_with("WARN ") && diagnostics[0].contains("unknown"),
                "unexpected diagnostic: {}",
                diagnostics[0]
            );
        }
        page if tab_selector_for(page).is_some() => {
            assert!(
                !unexpected_tab_bar,
                "UI_GALLERY={page} must show the page alone without a tab bar"
            );
            let expected_span = "gallery-build pages=1";
            assert!(
                captured.spans.values().any(|span| span == expected_span),
                "UI_GALLERY={page}: expected {expected_span}, got {:?}",
                captured.spans
            );
            let build_lines: Vec<_> = captured
                .lines
                .iter()
                .filter(|line| !line.contains(": TRACE "))
                .cloned()
                .collect();
            assert_eq!(
                build_lines,
                vec![format!(
                    "{expected_span}: DEBUG message=page placed page={page}"
                )],
                "UI_GALLERY={page}: unexpected non-trace lines: {:?}",
                captured.lines
            );
            assert!(
                captured
                    .lines
                    .iter()
                    .any(|line| line.contains(": TRACE") && line.contains(&format!("page={page}"))),
                "UI_GALLERY={page}: expected render trace in {:?}",
                captured.lines
            );
            assert!(
                diagnostics.is_empty(),
                "UI_GALLERY={page}: unexpected diagnostics: {diagnostics:?}"
            );
        }
        other => panic!("unexpected mode {other}"),
    }
}
