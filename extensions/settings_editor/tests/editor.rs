use gpui::{
    AppContext, ClipboardItem, IntoElement, Pixels, Styled, TestAppContext, VisualTestContext,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_settings::Settings;
use yard_shell::Extension;

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

#[cfg(target_os = "macos")]
const COPY: &str = "cmd-c";
#[cfg(not(target_os = "macos"))]
const COPY: &str = "ctrl-c";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-editor-{}-{}-{nanos:x}",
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
                window.simulate_next_frame(cx);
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

fn reveal(
    visual: &mut VisualTestContext,
    selector: &'static str,
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
) {
    for _ in 0..12 {
        let target = visual.debug_bounds(selector).expect("control to reveal");
        let viewport = visual.update(|window, _| window.viewport_size());
        if target.top() >= gpui::px(40.) && target.bottom() <= viewport.height - gpui::px(20.) {
            return;
        }
        let delta = if target.top() < gpui::px(40.) {
            160.
        } else {
            -160.
        };
        visual.simulate_event(gpui::ScrollEvent {
            position: gpui::point(target.center().x, viewport.height / 2.),
            delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(delta))),
            ..Default::default()
        });
        draw_frames(window, cx, 2);
    }
    panic!("could not reveal {selector}");
}

fn read_json(path: &Path) -> Value {
    let bytes = fs::read(path).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn fields_vertical_span(visual: &mut VisualTestContext) -> Pixels {
    let selectors = [
        "field:sample.preview",
        "field:sample.sort",
        "field:sample.page_size",
        "field:sample.greeting",
        "field:sample.advanced",
    ];
    let mut top = gpui::px(f32::INFINITY);
    let mut bottom = gpui::px(f32::NEG_INFINITY);
    for selector in selectors {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        top = top.min(bounds.top());
        bottom = bottom.max(bounds.bottom());
    }
    bottom - top
}

fn read_input_text(
    window: gpui::WindowHandle<yard_shell::Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    selector: &'static str,
) -> String {
    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    click(visual, selector);
    draw_frames(window, cx, 1);
    visual.simulate_keystrokes(SELECT_ALL);
    visual.simulate_keystrokes(COPY);
    draw_frames(window, cx, 1);
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default()
}

#[gpui::test]
fn settings_editor_edits_validates_resets_and_follows_settings_file(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(&settings_path, "{}\n").unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path.clone());
        yard_settings::watch(cx);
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
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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

    // Open the editor with `settings_editor::Open`; the section is listed.
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty()),
        "settings_editor::Open opens the page"
    );
    assert!(
        visual.debug_bounds("settings-nav:app:sample").is_some(),
        "the sample section is listed"
    );
    click(&mut visual, "settings-nav:app:sample");
    draw_frames(window, cx, 1);

    // Contract item 3: a shallow object exposes its nested fields in the app.
    let advanced = visual
        .debug_bounds("field:sample.advanced")
        .expect("field:sample.advanced is drawn");
    assert!(
        advanced.size.width >= gpui::px(120.) && advanced.size.height > gpui::px(0.),
        "field:sample.advanced draws nested controls: {advanced:?}"
    );
    assert!(visual.debug_bounds("field:sample.advanced.flag").is_some());

    // Toggling `field:sample.preview` writes `true`.
    click(&mut visual, "field:sample.preview");
    draw_frames(window, cx, 2);
    assert_eq!(read_json(&settings_path)["sample"]["preview"], json!(true));
    cx.read(|cx| assert!(yard_settings::get::<Sample>(cx).preview));

    // Choosing `"date"` in `field:sample.sort` writes `"date"`.
    if visual.debug_bounds("MENU_ITEM-date").is_none() {
        click(&mut visual, "field:sample.sort");
        draw_frames(window, cx, 3);
    }
    click(&mut visual, "MENU_ITEM-date");
    draw_frames(window, cx, 3);
    assert_eq!(read_json(&settings_path)["sample"]["sort"], json!("date"));
    cx.read(|cx| assert_eq!(yard_settings::get::<Sample>(cx).sort, Order::Date));

    // Entering `"30"` in `field:sample.page_size` and confirming writes 30.
    click(&mut visual, "field:sample.page_size");
    draw_frames(window, cx, 1);
    visual.simulate_keystrokes(SELECT_ALL);
    visual.simulate_input("30");
    visual.simulate_keystrokes("enter");
    draw_frames(window, cx, 2);
    assert_eq!(read_json(&settings_path)["sample"]["page_size"], json!(30));
    cx.read(|cx| assert_eq!(yard_settings::get::<Sample>(cx).page_size, 30));
    assert!(
        visual.debug_bounds("reset:sample.page_size").is_some(),
        "modified page_size shows its reset button"
    );

    // Entering `"0"` writes nothing and shows a message.
    let before_bytes = fs::read(&settings_path).unwrap();
    let before_span = fields_vertical_span(&mut visual);
    click(&mut visual, "field:sample.page_size");
    draw_frames(window, cx, 1);
    visual.simulate_keystrokes(SELECT_ALL);
    visual.simulate_input("0");
    visual.simulate_keystrokes("enter");
    draw_frames(window, cx, 2);
    assert_eq!(fs::read(&settings_path).unwrap(), before_bytes);
    cx.read(|cx| assert_eq!(yard_settings::get::<Sample>(cx).page_size, 30));
    let after_span = fields_vertical_span(&mut visual);
    assert!(
        after_span > before_span,
        "refused '0' shows a message under page_size ({after_span:?} > {before_span:?})"
    );

    // `reset:sample.page_size` removes it.
    click(&mut visual, "reset:sample.page_size");
    draw_frames(window, cx, 2);
    assert!(
        read_json(&settings_path)["sample"]
            .get("page_size")
            .is_none(),
        "reset:sample.page_size removes page_size from settings.json"
    );
    cx.read(|cx| assert_eq!(yard_settings::get::<Sample>(cx).page_size, 10));
    assert!(
        visual.debug_bounds("reset:sample.page_size").is_none(),
        "reset button disappears once page_size returns to default"
    );
    assert_eq!(
        read_input_text(window, cx, &mut visual, "field:sample.page_size"),
        "10"
    );

    // Changing `settings.json` on disk updates the shown value.
    fs::write(
        &settings_path,
        r#"{
  "sample": {
    "preview": false,
    "sort": "name",
    "page_size": 45,
    "greeting": "from disk"
  }
}
"#,
    )
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    draw_frames(window, cx, 2);

    cx.read(|cx| {
        let sample = yard_settings::get::<Sample>(cx);
        assert_eq!(sample.page_size, 45);
        assert_eq!(sample.greeting, "from disk");
    });
    assert!(visual.debug_bounds("reset:sample.page_size").is_some());
    assert!(visual.debug_bounds("reset:sample.greeting").is_some());
    // Contract item 4: explicit overrides remain resettable at the default.
    assert!(visual.debug_bounds("reset:sample.preview").is_some());
    assert!(visual.debug_bounds("reset:sample.sort").is_some());
    assert_eq!(
        read_input_text(window, cx, &mut visual, "field:sample.page_size"),
        "45"
    );
    assert_eq!(
        read_input_text(window, cx, &mut visual, "field:sample.greeting"),
        "from disk"
    );
    for (selector, key) in [
        ("reset:sample.preview", "preview"),
        ("reset:sample.sort", "sort"),
    ] {
        click(&mut visual, selector);
        draw_frames(window, cx, 2);
        assert!(read_json(&settings_path)["sample"].get(key).is_none());
        assert!(visual.debug_bounds(selector).is_none());
    }
    cx.read(|cx| {
        let sample = yard_settings::get::<Sample>(cx);
        assert!(!sample.preview);
        assert_eq!(sample.sort, Order::Name);
        assert_eq!(sample.page_size, 45);
        assert_eq!(sample.greeting, "from disk");
    });
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct NullableSection {
    nickname: Option<String>,
    keep: bool,
}

impl Settings for NullableSection {
    const KEY: &'static str = "nullable_sample";
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct ImpostorSample {
    preview: bool,
    extra: u32,
}

impl Settings for ImpostorSample {
    const KEY: &'static str = "sample";
}

#[gpui::test]
fn refused_write_from_switch_and_dropdown_shows_message_and_keeps_saved_value(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(&settings_path, r#"{"sample": {"sort": "date"}}"#).unwrap();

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
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    click(&mut visual, "settings-nav:app:sample");
    draw_frames(window, cx, 1);

    assert!(visual.debug_bounds("reset:sample.preview").is_none());
    assert!(visual.debug_bounds("reset:sample.sort").is_some());

    // Corrupt `settings.json` on disk so `write_value` refuses subsequent writes.
    let broken = b"{ not json";
    fs::write(&settings_path, broken).unwrap();

    // 1. Refused switch toggle shows a message under `preview` and keeps `false`.
    let sort_top_before = visual
        .debug_bounds("field:sample.sort")
        .expect("field:sample.sort is drawn")
        .top();
    click(&mut visual, "field:sample.preview");
    draw_frames(window, cx, 2);

    assert_eq!(fs::read(&settings_path).unwrap(), broken);
    cx.read(|cx| assert!(!yard_settings::get::<Sample>(cx).preview));
    assert!(
        visual.debug_bounds("reset:sample.preview").is_none(),
        "refused switch toggle must not mark preview modified"
    );
    let sort_top_after = visual
        .debug_bounds("field:sample.sort")
        .expect("field:sample.sort is drawn")
        .top();
    assert!(
        sort_top_after > sort_top_before,
        "refused switch toggle must show a message under preview ({sort_top_after:?} > {sort_top_before:?})"
    );

    // 2. Refused dropdown choice shows a message under `sort` and keeps saved `"date"`.
    let page_size_top_before = visual
        .debug_bounds("field:sample.page_size")
        .expect("field:sample.page_size is drawn")
        .top();
    if visual.debug_bounds("MENU_ITEM-name").is_none() {
        click(&mut visual, "field:sample.sort");
        draw_frames(window, cx, 3);
    }
    click(&mut visual, "MENU_ITEM-name");
    draw_frames(window, cx, 3);

    assert_eq!(fs::read(&settings_path).unwrap(), broken);
    cx.read(|cx| assert_eq!(yard_settings::get::<Sample>(cx).sort, Order::Date));
    assert!(
        visual.debug_bounds("reset:sample.sort").is_some(),
        "refused dropdown choice must keep saved 'date' value shown as modified"
    );
    let page_size_top_after = visual
        .debug_bounds("field:sample.page_size")
        .expect("field:sample.page_size is drawn")
        .top();
    assert!(
        page_size_top_after > page_size_top_before,
        "refused dropdown choice must show a message under sort ({page_size_top_after:?} > {page_size_top_before:?})"
    );
}

#[gpui::test]
fn clearing_nullable_text_field_resets_it(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(
        &settings_path,
        r#"{"nullable_sample": {"nickname": "alice", "keep": true}}"#,
    )
    .unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path.clone());
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);

        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);

        let sample = Extension::new(cx, "nullable_sample").unwrap();
        sample.register_editable_settings::<NullableSection>(cx);
        sample.register(cx, "nullable_sample.card", &[], |_, _, _, cx| {
            cx.new(|_| Card).into()
        });
        sample.place_root(cx, "root", "nullable_sample.card");
    });

    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    click(&mut visual, "settings-nav:app:nullable_sample");
    draw_frames(window, cx, 1);

    assert_eq!(
        read_input_text(window, cx, &mut visual, "field:nullable_sample.nickname"),
        "alice"
    );
    assert!(
        visual
            .debug_bounds("reset:nullable_sample.nickname")
            .is_some()
    );

    click(&mut visual, "field:nullable_sample.nickname");
    draw_frames(window, cx, 1);
    visual.simulate_keystrokes(SELECT_ALL);
    visual.simulate_keystrokes("backspace");
    visual.simulate_keystrokes("enter");
    draw_frames(window, cx, 2);

    cx.read(|cx| {
        assert_eq!(
            yard_settings::get::<NullableSection>(cx),
            &NullableSection {
                nickname: None,
                keep: true,
            }
        );
    });
    assert_eq!(
        read_json(&settings_path),
        json!({"nullable_sample": {"keep": true}})
    );
    assert!(
        visual
            .debug_bounds("reset:nullable_sample.nickname")
            .is_none()
    );
}

#[gpui::test]
fn nested_object_edits_in_app_without_creating_a_file_until_a_change(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let real_path = temp.path().join("settings.json");
    assert!(!real_path.exists());

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, real_path.clone());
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
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    click(&mut visual, "settings-nav:app:sample");
    draw_frames(window, cx, 1);

    // Contract item 3: focus the nested control without opening a file.
    assert!(visual.debug_bounds("field:sample.advanced.flag").is_some());
    let writes_before = cx.read(yard_settings::debug_write_count);
    visual.update(|window, cx| {
        let focus = settings_editor::debug_control_focus(window, cx, "field:sample.advanced.flag")
            .expect("nested switch is focusable");
        window.focus(&focus, cx);
    });
    draw_frames(window, cx, 2);
    assert!(
        !real_path.exists(),
        "focusing a nested field writes nothing"
    );
    assert_eq!(cx.read(yard_settings::debug_write_count), writes_before);
    click(&mut visual, "field:sample.advanced.flag");
    draw_frames(window, cx, 2);
    assert_eq!(
        read_json(&real_path),
        json!({"sample":{"advanced":{"flag":true}}})
    );
    cx.read(|cx| assert!(yard_settings::get::<Sample>(cx).advanced.flag));
    assert_eq!(cx.read(yard_settings::debug_write_count), writes_before + 1);
}

#[gpui::test]
fn describing_wrong_type_for_same_key_does_not_panic_editor(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(&settings_path, "{}\n").unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path);
        yard_settings::register::<Sample>(cx);
        yard_settings::describe::<ImpostorSample>(cx);

        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);

        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);
        editor.register(cx, "settings_editor.card", &[], |_, _, _, cx| {
            cx.new(|_| Card).into()
        });
        editor.place_root(cx, "root", "settings_editor.card");
    });

    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);

    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty()),
        "editor page opens without panicking"
    );
    assert!(visual.debug_bounds("settings-nav:app:sample").is_none());
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ThreeChoices {
    #[default]
    First,
    Second,
    Third,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct ChoiceSection {
    choice: ThreeChoices,
}

impl Settings for ChoiceSection {
    const KEY: &'static str = "choice_sample";
}

#[gpui::test]
fn escape_closes_open_dropdown_menu_and_keeps_settings_modal_open(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(&settings_path, "{}\n").unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path);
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
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    click(&mut visual, "settings-nav:app:sample");
    draw_frames(window, cx, 1);

    click(&mut visual, "field:sample.sort");
    draw_frames(window, cx, 3);
    assert!(
        visual.debug_bounds("MENU_ITEM-name").is_some(),
        "dropdown menu opens before Escape"
    );
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty())
    );

    visual.simulate_keystrokes("escape");
    draw_frames(window, cx, 2);

    assert!(
        visual.debug_bounds("MENU_ITEM-name").is_none(),
        "Escape closes the open dropdown menu"
    );
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty()),
        "Escape on an open dropdown menu must leave the settings page open"
    );
    assert!(visual.debug_bounds("field:sample.sort").is_some());
}

#[gpui::test]
fn up_down_and_enter_choose_dropdown_option_in_settings_editor(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(&settings_path, "{}\n").unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path.clone());
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);

        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);

        let sample = Extension::new(cx, "choice_sample").unwrap();
        sample.register_editable_settings::<ChoiceSection>(cx);
        sample.register(cx, "choice_sample.card", &[], |_, _, _, cx| {
            cx.new(|_| Card).into()
        });
        sample.place_root(cx, "root", "choice_sample.card");
    });

    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    click(&mut visual, "settings-nav:app:choice_sample");
    draw_frames(window, cx, 1);

    // From `first` (0): Down -> `second` (1), Down -> `third` (2), Up -> `second` (1), Enter selects `second`.
    click(&mut visual, "field:choice_sample.choice");
    draw_frames(window, cx, 3);
    assert!(visual.debug_bounds("MENU_ITEM-first").is_some());
    visual.simulate_keystrokes("down down up enter");
    draw_frames(window, cx, 3);

    assert!(
        visual.debug_bounds("MENU_ITEM-first").is_none(),
        "Enter closes the dropdown menu after choosing an option"
    );
    assert!(
        visual.update(|window, cx| !yard_shell::has_modal(window, cx)
            && !yard_shell::open_pages(window, cx).is_empty())
    );
    assert_eq!(
        read_json(&settings_path)["choice_sample"]["choice"],
        json!("second")
    );
    cx.read(|cx| {
        assert_eq!(
            yard_settings::get::<ChoiceSection>(cx).choice,
            ThreeChoices::Second
        );
    });

    // Reopen from `second` (1): Up -> `first` (0), Enter selects `first`.
    click(&mut visual, "field:choice_sample.choice");
    draw_frames(window, cx, 3);
    visual.simulate_keystrokes("up enter");
    draw_frames(window, cx, 3);

    assert!(visual.debug_bounds("MENU_ITEM-first").is_none());
    assert_eq!(
        read_json(&settings_path)["choice_sample"]["choice"],
        json!("first")
    );
    cx.read(|cx| {
        assert_eq!(
            yard_settings::get::<ChoiceSection>(cx).choice,
            ThreeChoices::First
        );
    });
}

#[gpui::test]
fn submitting_empty_nullable_text_field_clears_empty_string_override(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(
        &settings_path,
        r#"{"nullable_sample": {"nickname": "", "keep": true}}"#,
    )
    .unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path.clone());
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);

        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);

        let sample = Extension::new(cx, "nullable_sample").unwrap();
        sample.register_editable_settings::<NullableSection>(cx);
        sample.register(cx, "nullable_sample.card", &[], |_, _, _, cx| {
            cx.new(|_| Card).into()
        });
        sample.place_root(cx, "root", "nullable_sample.card");
    });

    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    click(&mut visual, "settings-nav:app:nullable_sample");
    draw_frames(window, cx, 1);

    cx.read(|cx| {
        assert_eq!(
            yard_settings::get::<NullableSection>(cx)
                .nickname
                .as_deref(),
            Some("")
        );
    });
    assert!(
        visual
            .debug_bounds("reset:nullable_sample.nickname")
            .is_some(),
        "empty-string override on nullable text field starts modified"
    );

    click(&mut visual, "field:nullable_sample.nickname");
    draw_frames(window, cx, 1);
    visual.simulate_keystrokes("enter");
    draw_frames(window, cx, 2);

    cx.read(|cx| {
        assert_eq!(
            yard_settings::get::<NullableSection>(cx),
            &NullableSection {
                nickname: None,
                keep: true,
            }
        );
    });
    assert_eq!(
        read_json(&settings_path),
        json!({"nullable_sample": {"keep": true}})
    );
    assert!(
        visual
            .debug_bounds("reset:nullable_sample.nickname")
            .is_none()
    );
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
enum CollidingDefaultChoice {
    #[default]
    #[serde(rename = "Use default")]
    UseDefault,
    #[serde(rename = "custom")]
    Custom,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct CollidingNullableChoiceSection {
    mode: Option<CollidingDefaultChoice>,
    keep: bool,
}

impl Settings for CollidingNullableChoiceSection {
    const KEY: &'static str = "colliding_nullable_choice";
}

#[gpui::test]
fn nullable_choice_with_use_default_variant_names_reset_option_use_default_setting(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(
        &settings_path,
        r#"{"colliding_nullable_choice": {"keep": true}}"#,
    )
    .unwrap();

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path.clone());
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);

        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);

        let sample = Extension::new(cx, "colliding_nullable_choice").unwrap();
        sample.register_editable_settings::<CollidingNullableChoiceSection>(cx);
        sample.register(cx, "colliding_nullable_choice.card", &[], |_, _, _, cx| {
            cx.new(|_| Card).into()
        });
        sample.place_root(cx, "root", "colliding_nullable_choice.card");
    });

    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    click(&mut visual, "settings-nav:app:colliding_nullable_choice");
    draw_frames(window, cx, 1);

    assert!(
        visual
            .debug_bounds("reset:colliding_nullable_choice.mode")
            .is_none()
    );

    click(&mut visual, "field:colliding_nullable_choice.mode");
    draw_frames(window, cx, 3);

    assert!(
        visual.debug_bounds("MENU_ITEM-Use default").is_some(),
        "enum variant renamed 'Use default' is shown"
    );
    assert!(
        visual.debug_bounds("MENU_ITEM-custom").is_some(),
        "enum variant 'custom' is shown"
    );
    assert!(
        visual
            .debug_bounds("MENU_ITEM-Use default setting")
            .is_some(),
        "reset option is named 'Use default setting' when a choice is already named 'Use default'"
    );

    // Choosing the `"Use default"` enum variant saves `"Use default"`, distinct from resetting.
    click(&mut visual, "MENU_ITEM-Use default");
    draw_frames(window, cx, 3);

    assert_eq!(
        read_json(&settings_path),
        json!({"colliding_nullable_choice": {"keep": true, "mode": "Use default"}})
    );
    cx.read(|cx| {
        assert_eq!(
            yard_settings::get::<CollidingNullableChoiceSection>(cx).mode,
            Some(CollidingDefaultChoice::UseDefault)
        );
    });
    assert!(
        visual
            .debug_bounds("reset:colliding_nullable_choice.mode")
            .is_some(),
        "choosing the 'Use default' variant marks the nullable field modified"
    );

    // Choosing `"Use default setting"` resets `mode` back to `None`.
    click(&mut visual, "field:colliding_nullable_choice.mode");
    draw_frames(window, cx, 3);
    click(&mut visual, "MENU_ITEM-Use default setting");
    draw_frames(window, cx, 3);

    assert_eq!(
        read_json(&settings_path),
        json!({"colliding_nullable_choice": {"keep": true}})
    );
    cx.read(|cx| {
        assert_eq!(
            yard_settings::get::<CollidingNullableChoiceSection>(cx).mode,
            None
        );
    });
    assert!(
        visual
            .debug_bounds("reset:colliding_nullable_choice.mode")
            .is_none()
    );
}

#[gpui::test]
fn theme_color_customizations_suggests_color_keys_and_edits_a_key_value_list(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path.clone());
        yard_ui::init(cx);
        yard_ui::apply_theme_setting(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);

        let sample = Extension::new(cx, "sample").unwrap();
        sample.register_colors(
            cx,
            &[yard_ui::ColorDefinition::new("badge", "Sample badge color")
                .light(gpui::rgb(0x102030))
                .dark(gpui::rgb(0x405060))],
        );
        yard_ui::describe_theme_settings(cx);

        let schema = yard_settings::json_schema(cx);
        let field = &schema["properties"]["theme"]["properties"]["color_customizations"];
        assert_eq!(field["type"], "object");
        assert_eq!(field["additionalProperties"]["type"], "string");
        let schema_text = schema["properties"]["theme"].to_string();
        assert!(
            schema_text.contains("\"background\""),
            "schema suggests built-ins"
        );
        assert!(
            schema_text.contains("\"sample.badge\""),
            "schema suggests registered IDs"
        );
        assert!(
            schema_text.contains("Sample badge color"),
            "schema includes the token description"
        );
        assert!(
            schema_text.contains("\"pattern\"") && schema_text.contains("[0-9"),
            "schema constrains color strings to hex"
        );

        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);
    });

    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    click(&mut visual, "settings-nav:appearance");
    draw_frames(window, cx, 1);

    assert!(!path.exists());
    reveal(
        &mut visual,
        "settings-advanced:appearance.advanced",
        window,
        cx,
    );
    click(&mut visual, "settings-advanced:appearance.advanced");
    draw_frames(window, cx, 2);
    reveal(&mut visual, "add:theme.color_customizations", window, cx);
    // Contract item 3: a homogeneous map uses an in-app key/value list.
    click(&mut visual, "add:theme.color_customizations");
    draw_frames(window, cx, 2);
    assert!(
        visual
            .debug_bounds("new-key:theme.color_customizations")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("new-value:theme.color_customizations")
            .is_some()
    );
    assert!(!path.exists(), "opening a map draft writes nothing");
    for (selector, text) in [
        ("new-key:theme.color_customizations", "sample.badge"),
        ("new-value:theme.color_customizations", "#123456"),
    ] {
        click(&mut visual, selector);
        visual.simulate_keystrokes(SELECT_ALL);
        visual.simulate_input(text);
        visual.simulate_keystrokes("enter");
        draw_frames(window, cx, 2);
    }
    click(&mut visual, "confirm-add:theme.color_customizations");
    draw_frames(window, cx, 2);
    assert_eq!(
        read_json(&path),
        json!({"theme":{"color_customizations":{"sample.badge":"#123456"}}}),
        "the key/value list saves the color map through the settings writer"
    );
    assert!(
        visual
            .debug_bounds("key:theme.color_customizations:sample.badge")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("value:theme.color_customizations:sample.badge")
            .is_some()
    );
}
#[gpui::test]
fn theme_dropdowns_keep_missing_selection_and_follow_catalog_updates(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings = temp.path().join("settings.json");
    let theme_dir = temp.path().join("themes");
    fs::create_dir(&theme_dir).unwrap();
    fs::write(
        &settings,
        r#"{"theme":{"mode":"dark","dark":"Missing Dark","light":"One Light"}}"#,
    )
    .unwrap();
    fs::write(
        theme_dir.join("contrast.json"),
        r#"{"name":"Editor HC","type":"hc-black","colors":{}}"#,
    )
    .unwrap();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings.clone());
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        yard_ui::init(cx);
        yard_ui::load_user_themes(cx, &theme_dir);
        yard_ui::apply_theme_setting(cx);
        yard_ui::describe_theme_settings(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);
        let editor = Extension::new(cx, "settings_editor").unwrap();
        settings_editor::init(cx, &editor);
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    visual.dispatch_action(settings_editor::Open);
    draw_frames(window, cx, 2);
    click(&mut visual, "settings-nav:appearance");
    draw_frames(window, cx, 1);

    let saved = read_json(&settings);
    click(&mut visual, "field:theme.dark");
    draw_frames(window, cx, 3);
    assert!(
        visual
            .debug_bounds("MENU_ITEM-Missing Dark (missing)")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("MENU_ITEM-Editor HC (High Contrast)")
            .is_some()
    );
    assert!(visual.debug_bounds("MENU_ITEM-One Light").is_none());
    // Selecting the initially highlighted item must keep the exact persisted name.
    visual.simulate_keystrokes("enter");
    draw_frames(window, cx, 3);
    assert!(
        visual
            .debug_bounds("MENU_ITEM-Editor HC (High Contrast)")
            .is_none()
    );
    assert_eq!(read_json(&settings), saved);

    click(&mut visual, "field:theme.dark");
    draw_frames(window, cx, 3);
    assert!(visual.debug_bounds("MENU_ITEM-One Dark").is_some());
    fs::remove_file(theme_dir.join("contrast.json")).unwrap();
    let replacement = theme_dir.join("replacement.json");
    fs::write(&replacement, r#"{"name":"Replacement Dark","colors":{}}"#).unwrap();
    cx.update(|cx| {
        yard_ui::load_user_themes(cx, &theme_dir);
    });
    draw_frames(window, cx, 3);
    assert!(
        visual.debug_bounds("MENU_ITEM-One Dark").is_none(),
        "the open menu must close on catalog change"
    );
    click(&mut visual, "field:theme.dark");
    draw_frames(window, cx, 3);
    assert!(visual.debug_bounds("MENU_ITEM-Replacement Dark").is_some());
    assert!(
        visual
            .debug_bounds("MENU_ITEM-Editor HC (High Contrast)")
            .is_none()
    );
    visual.simulate_keystrokes("escape");
    draw_frames(window, cx, 3);
    assert_eq!(read_json(&settings), saved);
    fs::remove_file(replacement).unwrap();
    fs::write(
        theme_dir.join("contrast.json"),
        r#"{"name":"Editor HC","type":"hc-black","colors":{}}"#,
    )
    .unwrap();

    // Publish to the catalog while the same editor remains open. The watcher
    // has its own startup integration tests.
    fs::write(
        theme_dir.join("new-light.json"),
        r#"{"name":"New Light","type":"light","colors":{}}"#,
    )
    .unwrap();
    cx.update(|cx| {
        yard_ui::load_user_themes(cx, &theme_dir);
    });
    draw_frames(window, cx, 1);
    click(&mut visual, "field:theme.light");
    draw_frames(window, cx, 3);
    assert!(visual.debug_bounds("MENU_ITEM-New Light").is_some());
    assert!(
        visual
            .debug_bounds("MENU_ITEM-Editor HC (High Contrast)")
            .is_none()
    );
    click(&mut visual, "MENU_ITEM-New Light");
    draw_frames(window, cx, 3);
    assert_eq!(read_json(&settings)["theme"]["light"], "New Light");
    assert_eq!(read_json(&settings)["theme"]["dark"], "Missing Dark");

    cx.update(|cx| yard_i18n::set_system_locale_for_tests(cx, Some("vi")));
    draw_frames(window, cx, 2);
    click(&mut visual, "field:theme.dark");
    draw_frames(window, cx, 3);
    assert!(
        visual
            .debug_bounds("MENU_ITEM-Editor HC (Tương phản cao)")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("MENU_ITEM-Editor HC (High Contrast)")
            .is_none()
    );
}

#[gpui::test]
fn theme_schema_suggests_catalog_names_and_allows_future_names(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let settings = temp.path().join("settings.json");
    let theme_dir = temp.path().join("themes");
    fs::write(&settings, "{}").unwrap();
    fs::create_dir(&theme_dir).unwrap();
    for (file, document) in [
        (
            "schema-dark.json",
            json!({"name":"Schema Dark","type":"dark","colors":{}}),
        ),
        (
            "schema-light.json",
            json!({"name":"Schema Light","type":"light","colors":{}}),
        ),
    ] {
        fs::write(theme_dir.join(file), document.to_string()).unwrap();
    }
    let tasks = cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings.clone());
        yard_ui::init(cx);
        yard_ui::load_user_themes(cx, &theme_dir);
        yard_ui::apply_theme_setting(cx);
        yard_ui::describe_theme_settings(cx);
        let schema = yard_settings::json_schema(cx);
        let mut tasks = Vec::new();
        for (field, appropriate, opposite) in [
            ("dark", "Schema Dark", "Schema Light"),
            ("light", "Schema Light", "Schema Dark"),
        ] {
            let field_schema = &schema["properties"]["theme"]["properties"][field];
            let hints = field_schema.to_string();
            assert!(hints.contains(appropriate), "{field}: {hints}");
            assert!(!hints.contains(opposite), "{field}: {hints}");
            assert!(
                accepts_theme_name(field_schema, "Not Installed Yet"),
                "{field} schema restricts names: {hints}"
            );
            tasks.push(yard_settings::write_value(
                cx,
                "theme",
                field,
                json!("Not Installed Yet"),
            ));
        }
        tasks
    });
    for task in tasks {
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        assert_eq!(
            slot.borrow_mut().take().expect("task did not complete"),
            yard_settings::WriteOutcome::Written
        );
    }
    let saved = read_json(&settings);
    assert_eq!(saved["theme"]["dark"], "Not Installed Yet");
    assert_eq!(saved["theme"]["light"], "Not Installed Yet");
}

// These are the Draft 7 keywords relevant to an open string field with
// optional enum suggestions. In particular, two matching oneOf branches fail.
fn accepts_theme_name(schema: &Value, name: &str) -> bool {
    let allows = |branch: &Value| accepts_theme_name(branch, name);
    schema != &Value::Bool(false)
        && schema.get("type").is_none_or(|kind| kind == "string")
        && schema.get("const").is_none_or(|value| value == name)
        && schema
            .get("enum")
            .and_then(Value::as_array)
            .is_none_or(|values| values.iter().any(|value| value == name))
        && schema.get("not").is_none_or(|excluded| !allows(excluded))
        && schema
            .get("allOf")
            .and_then(Value::as_array)
            .is_none_or(|branches| branches.iter().all(allows))
        && schema
            .get("anyOf")
            .and_then(Value::as_array)
            .is_none_or(|branches| branches.iter().any(allows))
        && schema
            .get("oneOf")
            .and_then(Value::as_array)
            .is_none_or(|branches| branches.iter().filter(|branch| allows(branch)).count() == 1)
}
