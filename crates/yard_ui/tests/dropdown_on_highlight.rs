use gpui::{
    Entity, IntoElement, KeyUpEvent, Keystroke, Modifiers, ParentElement, Render, SharedString,
    Styled, TestAppContext, VisualTestContext, Window, div, point, prelude::FluentBuilder, px,
    size,
};
use serde_json::json;
use std::{
    cell::RefCell,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_settings::WriteOutcome;
use yard_ui::Dropdown;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-dropdown-highlight-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Best-effort cleanup of the temporary test directory.
        fs::remove_dir_all(&self.0).ok();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Highlight(Option<usize>),
    Select(usize),
}

struct HighlightHost {
    shown: bool,
    selected: Option<usize>,
    options: Vec<SharedString>,
    events: Rc<RefCell<Vec<Event>>>,
}

impl Render for HighlightHost {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let on_select_events = self.events.clone();
        let on_highlight_events = self.events.clone();
        div().size_full().when(self.shown, |root| {
            root.child(
                Dropdown::new("fruits", "Fruits", self.options.clone(), self.selected)
                    .on_select(move |index, _, _| {
                        on_select_events.borrow_mut().push(Event::Select(index));
                    })
                    .on_highlight(move |index, _| {
                        on_highlight_events
                            .borrow_mut()
                            .push(Event::Highlight(index));
                    }),
            )
        })
    }
}

fn setup(
    cx: &mut TestAppContext,
    selected: Option<usize>,
    options: Vec<SharedString>,
) -> (
    VisualTestContext,
    Entity<HighlightHost>,
    Rc<RefCell<Vec<Event>>>,
    TempDir,
) {
    let dir = TempDir::new();
    let settings = dir.0.join("settings.json");
    fs::write(&settings, "{}\n").unwrap();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        yard_ui::init(cx);
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    let host_events = events.clone();
    let window = cx.open_window(size(px(500.), px(360.)), move |_, _| HighlightHost {
        shown: true,
        selected,
        options,
        events: host_events,
    });
    let host = window.update(cx, |_, _, cx| cx.entity()).unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    pump_frames(&mut visual);
    (visual, host, events, dir)
}

// Pumps scheduled frames without calling window.refresh().
fn pump_frames(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..3 {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
        });
        visual.run_until_parked();
    }
}

fn open_dropdown(visual: &mut VisualTestContext) {
    let trigger = visual
        .debug_bounds("fruits")
        .expect("dropdown trigger bounds");
    visual.simulate_click(trigger.center(), Modifiers::default());
    pump_frames(visual);
    assert!(
        visual.debug_bounds("menu-row-0").is_some(),
        "dropdown menu must be open"
    );
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    pump_frames(visual);
}

fn hover_row(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual.debug_bounds(selector).expect("menu row bounds");
    visual.simulate_mouse_move(bounds.center(), None, Modifiers::default());
    pump_frames(visual);
}

fn set_locale(cx: &mut TestAppContext, tag: &str) {
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    assert_eq!(
        slot.borrow_mut().take().expect("locale write completed"),
        WriteOutcome::Written
    );
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), tag));
}

#[gpui::test]
fn on_highlight_reports_keyboard_and_pointer_changes_without_duplicates(cx: &mut TestAppContext) {
    let options = vec![
        "Alpha".into(),
        "Beta".into(),
        "Cherry".into(),
        "Date".into(),
    ];
    let (mut visual, _host, events, _dir) = setup(cx, Some(0), options);

    open_dropdown(&mut visual);
    assert_eq!(*events.borrow(), vec![Event::Highlight(Some(0))]);

    // Down, Up, End, Home, typed letter, and pointer hover each report the new index.
    press_key(&mut visual, "down");
    press_key(&mut visual, "up");
    press_key(&mut visual, "end");
    press_key(&mut visual, "home");
    // Repeating Home on the first row and typing a non-matching letter send nothing.
    press_key(&mut visual, "home");
    press_key(&mut visual, "z");
    // Typed letter matching the already highlighted row sends nothing.
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    press_key(&mut visual, "a");
    // Typed letter matching another row reports its index.
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    press_key(&mut visual, "c");
    // Hovering a different row reports it; hovering the same row again sends nothing.
    hover_row(&mut visual, "menu-row-1");
    hover_row(&mut visual, "menu-row-1");

    assert_eq!(
        *events.borrow(),
        vec![
            Event::Highlight(Some(0)),
            Event::Highlight(Some(1)),
            Event::Highlight(Some(0)),
            Event::Highlight(Some(3)),
            Event::Highlight(Some(0)),
            Event::Highlight(Some(2)),
            Event::Highlight(Some(1)),
        ]
    );
}

// A dropdown that never opened sends no highlight callback, even when removed.
#[gpui::test]
fn on_highlight_sends_nothing_when_unopened_and_removed(cx: &mut TestAppContext) {
    let options = vec!["Alpha".into(), "Beta".into(), "Cherry".into()];
    let (mut visual, host, events, _dir) = setup(cx, Some(0), options);
    visual.update(|_, cx| {
        host.update(cx, |host, cx| {
            host.shown = false;
            cx.notify();
        });
    });
    pump_frames(&mut visual);
    assert!(
        events.borrow().is_empty(),
        "never opened: {:?}",
        events.borrow()
    );
}

// 1. Escape.
#[gpui::test]
fn on_highlight_sends_none_on_escape(cx: &mut TestAppContext) {
    let options = vec!["Alpha".into(), "Beta".into(), "Cherry".into()];
    let (mut visual, _host, events, _dir) = setup(cx, Some(0), options);
    open_dropdown(&mut visual);
    events.borrow_mut().clear();
    press_key(&mut visual, "escape");
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);
}

// 2. Tab.
#[gpui::test]
fn on_highlight_sends_none_on_tab(cx: &mut TestAppContext) {
    let options = vec!["Alpha".into(), "Beta".into(), "Cherry".into()];
    let (mut visual, _host, events, _dir) = setup(cx, Some(0), options);
    open_dropdown(&mut visual);
    events.borrow_mut().clear();
    press_key(&mut visual, "tab");
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);
}

// 3. Click outside.
#[gpui::test]
fn on_highlight_sends_none_on_click_outside(cx: &mut TestAppContext) {
    let options = vec!["Alpha".into(), "Beta".into(), "Cherry".into()];
    let (mut visual, _host, events, _dir) = setup(cx, Some(0), options);
    open_dropdown(&mut visual);
    events.borrow_mut().clear();
    visual.simulate_click(point(px(450.), px(320.)), Modifiers::default());
    pump_frames(&mut visual);
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);
}

// 4. Click on the trigger while open.
#[gpui::test]
fn on_highlight_sends_none_on_trigger_click(cx: &mut TestAppContext) {
    let options = vec!["Alpha".into(), "Beta".into(), "Cherry".into()];
    let (mut visual, _host, events, _dir) = setup(cx, Some(0), options);
    open_dropdown(&mut visual);
    events.borrow_mut().clear();
    let trigger = visual
        .debug_bounds("fruits")
        .expect("dropdown trigger bounds");
    visual.simulate_click(trigger.center(), Modifiers::default());
    pump_frames(&mut visual);
    assert!(visual.debug_bounds("menu-row-0").is_none());
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);
}

// 5. Choice: on_select runs before on_highlight(None).
#[gpui::test]
fn on_highlight_sends_none_after_select(cx: &mut TestAppContext) {
    let options = vec!["Alpha".into(), "Beta".into(), "Cherry".into()];
    let (mut visual, _host, events, _dir) = setup(cx, Some(0), options);
    open_dropdown(&mut visual);
    press_key(&mut visual, "down");
    events.borrow_mut().clear();
    press_key(&mut visual, "enter");
    assert_eq!(
        *events.borrow(),
        vec![Event::Select(1), Event::Highlight(None)]
    );
}

// 6. Change of language.
#[gpui::test]
fn on_highlight_sends_none_on_locale_change(cx: &mut TestAppContext) {
    let options = vec!["Alpha".into(), "Beta".into(), "Cherry".into()];
    let (mut visual, _host, events, _dir) = setup(cx, Some(0), options);
    open_dropdown(&mut visual);
    events.borrow_mut().clear();
    set_locale(cx, "vi");
    pump_frames(&mut visual);
    assert!(visual.debug_bounds("menu-row-0").is_none());
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);
}

// 7. Element holding the dropdown is no longer drawn.
#[gpui::test]
fn on_highlight_sends_none_when_trigger_unmounted(cx: &mut TestAppContext) {
    let options = vec!["Alpha".into(), "Beta".into(), "Cherry".into()];
    let (mut visual, host, events, _dir) = setup(cx, Some(0), options);
    open_dropdown(&mut visual);
    events.borrow_mut().clear();
    visual.update(|_, cx| {
        host.update(cx, |host, cx| {
            host.shown = false;
            cx.notify();
        });
    });
    pump_frames(&mut visual);
    assert!(visual.debug_bounds("menu-row-0").is_none());
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);
}
