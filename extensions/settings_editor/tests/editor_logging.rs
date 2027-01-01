use gpui::{AppContext, IntoElement, Styled, TestAppContext, VisualTestContext};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::group_and_descendants;
use yard_settings::Settings;
use yard_shell::Extension;

yard_log_capture::install_before_main!();

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

const SECRET_INITIAL: &str = "editor-secret-initial-6a1f9c";
const SECRET_UPDATED: &str = "editor-secret-updated-4d8e2b";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-editor-logging-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Order {
    #[default]
    Name,
    Date,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Advanced {
    flag: bool,
}

/// Test section
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Sample {
    /// Show the preview.
    preview: bool,
    /// Sort order.
    sort: Order,
    /// Items per page.
    #[schemars(range(min = 1, max = 100))]
    page_size: u32,
    /// Greeting.
    greeting: String,
    /// Nested.
    advanced: Advanced,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            preview: false,
            sort: Order::Name,
            page_size: 10,
            greeting: "hi".into(),
            advanced: Advanced::default(),
        }
    }
}

impl Settings for Sample {
    const KEY: &'static str = "sample";
}

struct Card;

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

fn draw_frames(
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
    frames: usize,
) {
    for _ in 0..frames {
        gpui::AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            })
            .unwrap();
        cx.run_until_parked();
    }
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

fn clean_field(value: &str) -> &str {
    value.trim_matches('"')
}

#[gpui::test]
fn opening_changing_and_refusing_in_the_editor_log_contract_groups_without_values(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(
        &settings_path,
        serde_json::to_vec(&json!({
            "sample": {
                "greeting": SECRET_INITIAL
            }
        }))
        .unwrap(),
    )
    .unwrap();

    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings_path.clone());
            yard_ui::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_ui::bind_text_input_keys(cx);

            let editor = Extension::new(cx, "settings_editor").unwrap();
            settings_editor::init(cx, &editor);

            let sample = Extension::new(cx, "sample").unwrap();
            sample.register_editable_settings::<Sample>(cx);
            sample.register(cx, "sample.card", &[], |_, _, _, cx| {
                cx.new(|_| Card).into()
            });
            sample.place_root(cx, "root", "sample.card");
        });

        let window = {
            let __yard_open = cx
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
        cx.simulate_window_resize(window.into(), gpui::size(gpui::px(1000.), gpui::px(800.)));
        draw_frames(window, cx, 1);

        let mut visual = VisualTestContext::from_window(window.into(), cx);

        // 1. `settings-editor-open` with `opened`
        visual.dispatch_action(settings_editor::Open);
        draw_frames(window, cx, 2);
        click(&mut visual, "settings-nav:app:sample");
        draw_frames(window, cx, 1);

        // 2. `settings-editor-change{section, field}` around a write (with a secret value)
        click(&mut visual, "field:sample.greeting");
        draw_frames(window, cx, 1);
        visual.simulate_keystrokes(SELECT_ALL);
        visual.simulate_input(SECRET_UPDATED);
        visual.simulate_keystrokes("enter");
        draw_frames(window, cx, 2);

        // 3. `info` `refused` for `"0"`
        click(&mut visual, "field:sample.page_size");
        draw_frames(window, cx, 1);
        visual.simulate_keystrokes(SELECT_ALL);
        visual.simulate_input("0");
        visual.simulate_keystrokes("enter");
        draw_frames(window, cx, 2);

        let groups = trace.groups();
        let lines = trace.lines();

        // Check `settings-editor-open` with `opened`.
        let open_span = groups
            .iter()
            .find(|span| span.name == "settings-editor-open")
            .unwrap_or_else(|| panic!("expected settings-editor-open span in {groups:#?}"));
        assert!(open_span.entered, "settings-editor-open must be entered");
        assert_eq!(open_span.level, tracing::Level::INFO);
        let open_subtree = group_and_descendants(&groups, open_span.id);
        assert!(
            lines.iter().any(|event| {
                event.group.is_some_and(|id| open_subtree.contains(&id))
                    && event.level == tracing::Level::DEBUG
                    && event.message == "opened"
            }),
            "expected DEBUG 'opened' inside settings-editor-open, got {lines:#?}"
        );

        // Check `settings-editor-change{section, field}` around a write.
        let change_span = groups
            .iter()
            .find(|span| {
                span.name == "settings-editor-change"
                    && span.fields.get("section").map(|s| clean_field(s)) == Some("sample")
                    && span.fields.get("field").map(|s| clean_field(s)) == Some("greeting")
            })
            .unwrap_or_else(|| {
                panic!("expected settings-editor-change{{section=sample, field=greeting}} in {groups:#?}")
            });
        assert!(
            change_span.entered,
            "settings-editor-change must be entered"
        );
        assert_eq!(change_span.level, tracing::Level::INFO);

        let write_span = groups
            .iter()
            .find(|span| {
                span.name == "settings-write"
                    && span.fields.get("section").map(|s| clean_field(s)) == Some("sample")
                    && span.fields.get("field").map(|s| clean_field(s)) == Some("greeting")
            })
            .unwrap_or_else(|| {
                panic!("expected settings-write{{section=sample, field=greeting}} in {groups:#?}")
            });
        assert!(
            group_and_descendants(&groups, change_span.id).contains(&write_span.id),
            "settings-editor-change must wrap settings-write: change={change_span:#?}, write={write_span:#?}"
        );

        // Check `info` `refused` for `"0"`.
        assert!(
            lines.iter().any(|event| {
                event.target.starts_with("settings_editor")
                    && event.level == tracing::Level::INFO
                    && event.message == "refused"
                    && event
                        .fields
                        .get("reason")
                        .is_some_and(|reason| !clean_field(reason).trim().is_empty())
            }),
            "expected INFO 'refused' with reason for '0', got {lines:#?}"
        );

        trace.assert_absent(
            &[SECRET_INITIAL, SECRET_UPDATED],
            "setting value leaked into logs",
        );
        let errors: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|r| {
                (r.target.starts_with("yard") || r.target.starts_with("settings_editor"))
                    && r.level == log::Level::Error
            })
            .collect();
        assert!(
            errors.is_empty(),
            "unexpected ERROR diagnostics: {errors:#?}"
        );
    });
}
