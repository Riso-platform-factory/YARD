#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

use gpui::{
    AppContext, Entity, FocusHandle, InteractiveElement, IntoElement, KeyBinding, KeyDownEvent,
    KeyUpEvent, Keystroke, Modifiers, ParentElement, Render, SharedString, Styled, TestAppContext,
    VisualTestContext, Window, accesskit::Action, div, point, prelude::FluentBuilder, px, rems,
    size,
};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    fs,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_settings::WriteOutcome;
use yard_ui::{Button, Dropdown, Toolbar, v_flex};

gpui::actions!(dropdown_searchable_test, [DismissHost, NextStop, PrevStop]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Highlight(Option<usize>),
    Select(usize),
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-ui-dropdown-searchable-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

struct SearchableHost {
    shown: bool,
    disabled: bool,
    initially_open: bool,
    selected: Option<usize>,
    options: Vec<SharedString>,
    events: Rc<RefCell<Vec<Event>>>,
    host_dismissals: Rc<Cell<usize>>,
    root: FocusHandle,
    before: FocusHandle,
    trigger: FocusHandle,
    after: FocusHandle,
    top: gpui::Pixels,
    left: gpui::Pixels,
    trigger_width: Option<gpui::Pixels>,
    second_options: Option<Vec<SharedString>>,
    tooltip_text: Option<&'static str>,
}

impl SearchableHost {
    fn new(
        cx: &mut gpui::Context<Self>,
        options: Vec<SharedString>,
        selected: Option<usize>,
    ) -> Self {
        Self {
            shown: true,
            disabled: false,
            initially_open: false,
            selected,
            options,
            events: Rc::new(RefCell::new(Vec::new())),
            host_dismissals: Rc::new(Cell::new(0)),
            root: cx.focus_handle(),
            before: cx.focus_handle().tab_stop(true),
            trigger: cx.focus_handle(),
            after: cx.focus_handle().tab_stop(true),
            top: px(16.),
            left: px(16.),
            trigger_width: None,
            second_options: None,
            tooltip_text: None,
        }
    }
}

impl Render for SearchableHost {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let on_select_events = self.events.clone();
        let on_highlight_events = self.events.clone();
        let host_dismissals = self.host_dismissals.clone();
        let trigger_focus = self.trigger.clone();
        let before_focus = self.before.clone();
        let after_focus = self.after.clone();
        let tooltip = self.tooltip_text;

        let dropdown = Dropdown::new("choice", "Choice", self.options.clone(), self.selected)
            .searchable()
            .with_focus_handle(trigger_focus)
            .disabled(self.disabled)
            .when(self.initially_open, Dropdown::initially_open)
            .when_some(tooltip, |d, text| {
                d.tooltip(move |_, cx| cx.new(|_| TooltipView(text)).into())
            })
            .on_select(move |index, _, _| {
                on_select_events.borrow_mut().push(Event::Select(index));
            })
            .on_highlight(move |index, _| {
                on_highlight_events
                    .borrow_mut()
                    .push(Event::Highlight(index));
            });

        let second = self.second_options.clone().map(|opts| {
            div()
                .absolute()
                .top(self.top)
                .left(self.left + px(240.))
                .child(
                    Dropdown::new("second", "Second", opts, Some(0))
                        .searchable()
                        .on_select(|_, _, _| {}),
                )
        });

        div()
            .id("root")
            .key_context("Host")
            .on_action(move |_: &DismissHost, _, _| {
                host_dismissals.set(host_dismissals.get() + 1);
            })
            .size_full()
            .relative()
            .child(
                div()
                    .id("before")
                    .debug_selector(|| "before".into())
                    .absolute()
                    .top(px(16.))
                    .left(px(500.))
                    .w(px(60.))
                    .h(px(28.))
                    .tab_index(0)
                    .track_focus(&before_focus),
            )
            .when(self.shown, |root| {
                root.child(
                    div()
                        .absolute()
                        .top(self.top)
                        .left(self.left)
                        .when_some(self.trigger_width, |d, w| d.w(w))
                        .child(dropdown),
                )
            })
            .children(second)
            .child(
                div()
                    .id("after")
                    .debug_selector(|| "after".into())
                    .absolute()
                    .top(px(60.))
                    .left(px(500.))
                    .w(px(60.))
                    .h(px(28.))
                    .tab_index(0)
                    .track_focus(&after_focus),
            )
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

struct TooltipView(&'static str);

impl Render for TooltipView {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().child(self.0)
    }
}

fn setup_with(
    cx: &mut TestAppContext,
    window_size: gpui::Size<gpui::Pixels>,
    build: impl FnOnce(&mut gpui::Context<SearchableHost>) -> SearchableHost + 'static,
) -> (VisualTestContext, Entity<SearchableHost>, TempDir) {
    let dir = TempDir::new();
    let settings = dir.0.join("settings.json");
    fs::write(&settings, "{}\n").unwrap();
    cx.update(|cx| {
        cx.bind_keys([KeyBinding::new("escape", DismissHost, Some("Host"))]);
        yard_settings::init(cx);
        yard_settings::load(cx, settings);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
    });
    let window = cx.open_window(window_size, |_, cx| build(cx));
    let host = window.entity(cx).unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();
    pump_frames(&mut visual, 3);
    (visual, host, dir)
}

fn pump_frames(visual: &mut VisualTestContext, frames: usize) {
    visual.run_until_parked();
    for _ in 0..frames {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(KeyUpEvent { keystroke });
    pump_frames(visual, 2);
}

fn type_text(visual: &mut VisualTestContext, text: &str) {
    visual.simulate_input(text);
    pump_frames(visual, 2);
}

fn open_by_click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual.debug_bounds(selector).expect("trigger bounds");
    visual.simulate_click(bounds.center(), Modifiers::default());
    pump_frames(visual, 3);
    let tree = a11y::draw_active_tree(visual);
    assert!(
        tree.nodes
            .iter()
            .any(|(_, n)| n.role() == gpui::Role::TextInput),
        "searchable popup must open after clicking {selector}"
    );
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
    assert_eq!(slot.borrow_mut().take(), Some(WriteOutcome::Written));
}

#[gpui::test]
fn opens_by_click_enter_space_and_expand_action(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = vec!["Alpha".into(), "Beta".into(), "Gamma".into()];
    let (mut visual, host, _dir) = setup_with(cx, size(px(640.), px(480.)), move |cx| {
        SearchableHost::new(cx, options, Some(1))
    });
    let trigger_focus = host.read_with(&visual, |h, _| h.trigger.clone());

    // Click opens and moves keyboard focus into the query field (not the trigger).
    open_by_click(&mut visual, "choice");
    assert_ne!(
        visual.update(|w, cx| w.focused(cx)),
        Some(trigger_focus.clone()),
        "query input must hold focus while open"
    );
    press_key(&mut visual, "escape");
    assert!(visual.debug_bounds("PICKER-ROW-0").is_none());
    assert_eq!(
        visual.update(|w, cx| w.focused(cx)),
        Some(trigger_focus.clone())
    );

    // Enter and Space open when trigger is focused.
    for key in ["enter", "space"] {
        visual.update(|w, cx| w.focus(&trigger_focus, cx));
        pump_frames(&mut visual, 1);
        press_key(&mut visual, key);
        assert!(
            visual.debug_bounds("PICKER-ROW-0").is_some(),
            "{key} must open searchable dropdown"
        );
        assert_ne!(
            visual.update(|w, cx| w.focused(cx)),
            Some(trigger_focus.clone())
        );
        press_key(&mut visual, "escape");
        assert!(visual.debug_bounds("PICKER-ROW-0").is_none());
    }

    // AccessKit advertises Expand/Collapse on the trigger.
    let tree = a11y::draw_active_tree(&mut visual);
    let (_, combo) = a11y::find_in(&tree, a11y::root_id(&tree), gpui::Role::ComboBox, "Choice");
    assert!(combo.supports_action(Action::Expand));
    assert!(combo.supports_action(Action::Collapse));
}

#[gpui::test]
fn initially_open_opens_and_focuses_query(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = vec!["Red".into(), "Blue".into()];
    let (mut visual, host, _dir) = setup_with(cx, size(px(640.), px(480.)), move |cx| {
        let mut h = SearchableHost::new(cx, options, Some(0));
        h.initially_open = true;
        h
    });
    let trigger = host.read_with(&visual, |h, _| h.trigger.clone());
    assert!(
        visual.debug_bounds("PICKER-ROW-0").is_some(),
        "initially_open must open the searchable dropdown"
    );
    assert_ne!(visual.update(|w, cx| w.focused(cx)), Some(trigger));
}

#[gpui::test]
fn present_choice_is_selected_and_scrolled_into_view_on_open(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = (0..30).map(|i| format!("Option {i:02}").into()).collect();
    let (mut visual, _host, _dir) = setup_with(cx, size(px(640.), px(480.)), move |cx| {
        SearchableHost::new(cx, options, Some(22))
    });

    open_by_click(&mut visual, "choice");
    assert!(
        visual.debug_bounds("PICKER-ROW-22").is_some(),
        "present choice (row 22) must be scrolled into view on open"
    );
    let tree = a11y::draw_active_tree(&mut visual);
    let (_, input) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == gpui::Role::TextInput)
        .expect("query input");
    assert_eq!(input.placeholder(), Some("Search"));
    let active = a11y::node(&tree, input.active_descendant().expect("active option"));
    assert_eq!(active.label(), Some("Option 22"));
    assert_eq!(active.is_selected(), Some(true));
}

#[gpui::test]
fn typing_filters_navigation_moves_and_enter_or_click_selects_once_and_closes(
    cx: &mut TestAppContext,
) {
    let options: Vec<SharedString> = (0..30).map(|i| format!("Font {i:02}").into()).collect();
    let (mut visual, host, _dir) = setup_with(cx, size(px(640.), px(480.)), move |cx| {
        SearchableHost::new(cx, options, Some(0))
    });
    let events = host.read_with(&visual, |h, _| h.events.clone());
    let trigger_focus = host.read_with(&visual, |h, _| h.trigger.clone());

    events.borrow_mut().clear();
    open_by_click(&mut visual, "choice");
    press_key(&mut visual, "down");
    press_key(&mut visual, "ctrl-n");
    press_key(&mut visual, "up");
    press_key(&mut visual, "ctrl-p");
    press_key(&mut visual, "pagedown");
    press_key(&mut visual, "pageup");
    {
        let nav = events.borrow();
        assert_eq!(
            nav.len(),
            7,
            "expected 7 navigation highlight events: {nav:?}"
        );
        assert_eq!(
            &nav[..5],
            &[
                Event::Highlight(Some(0)),
                Event::Highlight(Some(1)),
                Event::Highlight(Some(2)),
                Event::Highlight(Some(1)),
                Event::Highlight(Some(0)),
            ],
            "open, down, ctrl-n, up, ctrl-p highlight sequence: {nav:?}"
        );
        match nav[5] {
            Event::Highlight(Some(n)) => {
                assert!(n > 1, "pagedown must move past index 1, got {n}");
            }
            other => panic!("expected Highlight(Some(n)) for pagedown, got {other:?}"),
        }
        assert_eq!(
            nav[6],
            Event::Highlight(Some(0)),
            "pageup must return to index 0: {nav:?}"
        );
    }
    press_key(&mut visual, "pageup");
    assert_eq!(
        events.borrow().len(),
        7,
        "pageup while already at index 0 must report nothing: {:?}",
        events.borrow()
    );

    // Filter down and confirm with Enter; on_select receives the original index (17).
    events.borrow_mut().clear();
    type_text(&mut visual, "17");
    press_key(&mut visual, "enter");
    assert!(visual.debug_bounds("PICKER-ROW-0").is_none());
    assert_eq!(
        visual.update(|w, cx| w.focused(cx)),
        Some(trigger_focus.clone())
    );
    assert_eq!(
        *events.borrow(),
        vec![
            Event::Highlight(Some(17)),
            Event::Select(17),
            Event::Highlight(None)
        ]
    );

    // Reopen, filter, and click the row; on_select receives original index (24) once.
    events.borrow_mut().clear();
    open_by_click(&mut visual, "choice");
    type_text(&mut visual, "24");
    let row = visual.debug_bounds("PICKER-ROW-0").expect("filtered row 0");
    visual.simulate_click(row.center(), Modifiers::default());
    pump_frames(&mut visual, 2);
    assert!(visual.debug_bounds("PICKER-ROW-0").is_none());
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(trigger_focus));
    assert!(
        events
            .borrow()
            .iter()
            .filter(|e| matches!(e, Event::Select(24)))
            .count()
            == 1,
        "clicking a filtered row must call on_select(24) once: {:?}",
        events.borrow()
    );
    assert_eq!(events.borrow().last(), Some(&Event::Highlight(None)));
}

#[gpui::test]
fn enter_with_no_match_does_nothing(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = vec!["Alpha".into(), "Beta".into()];
    let (mut visual, host, _dir) = setup_with(cx, size(px(640.), px(480.)), move |cx| {
        SearchableHost::new(cx, options, Some(0))
    });
    let events = host.read_with(&visual, |h, _| h.events.clone());

    open_by_click(&mut visual, "choice");
    type_text(&mut visual, "zzzz");
    events.borrow_mut().clear();
    press_key(&mut visual, "enter");
    assert!(
        events
            .borrow()
            .iter()
            .all(|e| !matches!(e, Event::Select(_))),
        "Enter with no match must not select: {:?}",
        events.borrow()
    );
    let tree = a11y::draw_active_tree(&mut visual);
    assert!(
        tree.nodes
            .iter()
            .any(|(_, n)| n.role() == gpui::Role::TextInput),
        "popup remains open after Enter with no match"
    );
}

#[gpui::test]
fn escape_closes_only_popup_without_choice_and_restores_focus(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = vec!["Alpha".into(), "Beta".into()];
    let (mut visual, host, _dir) = setup_with(cx, size(px(640.), px(480.)), move |cx| {
        SearchableHost::new(cx, options, Some(0))
    });
    let trigger_focus = host.read_with(&visual, |h, _| h.trigger.clone());
    let dismissals = host.read_with(&visual, |h, _| h.host_dismissals.clone());
    let events = host.read_with(&visual, |h, _| h.events.clone());

    visual.update(|w, cx| w.focus(&trigger_focus, cx));
    pump_frames(&mut visual, 1);
    open_by_click(&mut visual, "choice");
    events.borrow_mut().clear();
    press_key(&mut visual, "escape");

    assert!(visual.debug_bounds("PICKER-ROW-0").is_none());
    assert_eq!(dismissals.get(), 0, "Escape must not reach enclosing Host");
    assert_eq!(visual.update(|w, cx| w.focused(cx)), Some(trigger_focus));
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);

    press_key(&mut visual, "escape");
    assert_eq!(dismissals.get(), 1, "after closing, Escape reaches Host");
}

#[gpui::test]
fn tab_and_shift_tab_close_without_choice_and_move_focus_from_trigger(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = vec!["Alpha".into(), "Beta".into()];
    let (mut visual, host, _dir) = setup_with(cx, size(px(640.), px(480.)), move |cx| {
        SearchableHost::new(cx, options, Some(0))
    });
    let before = host.read_with(&visual, |h, _| h.before.clone());
    let after = host.read_with(&visual, |h, _| h.after.clone());
    let events = host.read_with(&visual, |h, _| h.events.clone());

    open_by_click(&mut visual, "choice");
    events.borrow_mut().clear();
    press_key(&mut visual, "tab");
    assert!(visual.debug_bounds("PICKER-ROW-0").is_none());
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);
    assert_eq!(
        visual.update(|w, cx| w.focused(cx)),
        Some(after),
        "Tab closes popup and advances focus past trigger"
    );

    open_by_click(&mut visual, "choice");
    events.borrow_mut().clear();
    press_key(&mut visual, "shift-tab");
    assert!(visual.debug_bounds("PICKER-ROW-0").is_none());
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);
    assert_eq!(
        visual.update(|w, cx| w.focused(cx)),
        Some(before),
        "Shift-Tab closes popup and moves focus before trigger"
    );
}

#[gpui::test]
fn click_outside_and_trigger_click_close_without_choice(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = vec!["Alpha".into(), "Beta".into()];
    let (mut visual, host, _dir) = setup_with(cx, size(px(640.), px(480.)), move |cx| {
        SearchableHost::new(cx, options, Some(0))
    });
    let events = host.read_with(&visual, |h, _| h.events.clone());

    open_by_click(&mut visual, "choice");
    events.borrow_mut().clear();
    visual.simulate_click(point(px(580.), px(420.)), Modifiers::default());
    pump_frames(&mut visual, 2);
    assert!(visual.debug_bounds("PICKER-ROW-0").is_none());
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);

    open_by_click(&mut visual, "choice");
    events.borrow_mut().clear();
    let trigger = visual.debug_bounds("choice").expect("trigger bounds");
    visual.simulate_click(trigger.center(), Modifiers::default());
    pump_frames(&mut visual, 2);
    assert!(visual.debug_bounds("PICKER-ROW-0").is_none());
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);
}

#[gpui::test]
fn locale_change_trigger_unmount_and_window_deactivation_close_popup(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = vec!["Alpha".into(), "Beta".into()];
    let (mut visual, host, _dir) = setup_with(cx, size(px(640.), px(480.)), move |cx| {
        SearchableHost::new(cx, options, Some(0))
    });
    let events = host.read_with(&visual, |h, _| h.events.clone());

    // Language change closes popup and sends Highlight(None).
    open_by_click(&mut visual, "choice");
    events.borrow_mut().clear();
    set_locale(cx, "vi");
    pump_frames(&mut visual, 2);
    assert!(visual.debug_bounds("PICKER-ROW-0").is_none());
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);

    // Window deactivation closes popup and sends Highlight(None).
    visual.update(|w, _| w.activate_window());
    pump_frames(&mut visual, 1);
    open_by_click(&mut visual, "choice");
    events.borrow_mut().clear();
    visual.deactivate_window();
    pump_frames(&mut visual, 2);
    assert!(visual.debug_bounds("PICKER-ROW-0").is_none());
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);

    // Trigger leaving window closes popup and sends Highlight(None).
    visual.update(|w, _| w.activate_window());
    pump_frames(&mut visual, 1);
    open_by_click(&mut visual, "choice");
    events.borrow_mut().clear();
    visual.update(|_, cx| {
        host.update(cx, |h, cx| {
            h.shown = false;
            cx.notify();
        });
    });
    pump_frames(&mut visual, 2);
    assert!(visual.debug_bounds("PICKER-ROW-0").is_none());
    assert_eq!(*events.borrow(), vec![Event::Highlight(None)]);
}

#[gpui::test]
fn popup_sizing_min_width_max_height_viewport_bounds_and_opens_above(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = (0..40).map(|i| format!("Row {i:02}").into()).collect();
    let window_size = size(px(640.), px(480.));
    let (mut visual, host, _dir) = setup_with(cx, window_size, move |cx| {
        let mut h = SearchableHost::new(cx, options, Some(0));
        h.trigger_width = Some(px(90.));
        h
    });

    open_by_click(&mut visual, "choice");
    let trigger = visual.debug_bounds("choice").expect("trigger bounds");
    let row0 = visual.debug_bounds("PICKER-ROW-0").expect("row 0");
    let rem = visual.update(|w, _| w.rem_size());
    let min_width = rems(12.5).to_pixels(rem);
    let max_list_height = rems(18.).to_pixels(rem);

    assert!(
        row0.size.width >= trigger.size.width - px(2.) && row0.size.width >= min_width - px(24.),
        "popup row width ({:?}) should reflect min width {min_width:?} and trigger width {:?}",
        row0.size.width,
        trigger.size.width
    );
    let visible_rows: Vec<_> = (0..40)
        .filter_map(|i| visual.debug_bounds(Box::leak(format!("PICKER-ROW-{i}").into_boxed_str())))
        .collect();
    let list_span = visible_rows.last().unwrap().bottom() - visible_rows[0].top();
    assert!(
        list_span <= max_list_height + row0.size.height,
        "list height ({list_span:?}) must stay within 18 rem ({max_list_height:?})"
    );
    assert!(row0.left() >= px(0.) && row0.right() <= window_size.width);
    assert!(visible_rows.last().unwrap().bottom() <= window_size.height);

    // Move trigger near bottom so popup opens above it.
    press_key(&mut visual, "escape");
    visual.update(|_, cx| {
        host.update(cx, |h, cx| {
            h.top = px(430.);
            cx.notify();
        });
    });
    pump_frames(&mut visual, 2);
    open_by_click(&mut visual, "choice");
    let bottom_trigger = visual.debug_bounds("choice").expect("bottom trigger");
    let above_rows: Vec<_> = (0..40)
        .filter_map(|i| visual.debug_bounds(Box::leak(format!("PICKER-ROW-{i}").into_boxed_str())))
        .collect();
    let first_above = above_rows.first().expect("first visible row above");
    let last_above = above_rows.last().expect("last visible row above");
    assert!(
        first_above.top() >= px(0.),
        "first visible row above trigger must stay inside window: row={first_above:?}"
    );
    assert!(
        last_above.bottom() <= bottom_trigger.top(),
        "last visible row must sit above trigger when there is more room above: last={last_above:?}, trigger={bottom_trigger:?}"
    );
}

#[gpui::test]
fn one_popup_at_a_time_in_shared_overlay(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = vec!["Alpha".into(), "Beta".into()];
    let second: Vec<SharedString> = vec!["One".into(), "Two".into()];
    let (mut visual, _host, _dir) = setup_with(cx, size(px(640.), px(480.)), move |cx| {
        let mut h = SearchableHost::new(cx, options, Some(0));
        h.second_options = Some(second);
        h
    });

    open_by_click(&mut visual, "choice");
    let tree1 = a11y::draw_active_tree(&mut visual);
    assert!(
        tree1
            .nodes
            .iter()
            .any(|(_, n)| n.role() == gpui::Role::ListBoxOption && n.label() == Some("Alpha"))
    );

    open_by_click(&mut visual, "second");
    let tree2 = a11y::draw_active_tree(&mut visual);
    let listboxes = tree2
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == gpui::Role::ListBox)
        .count();
    assert_eq!(
        listboxes, 1,
        "only one searchable popup may be open at a time"
    );
    assert!(
        tree2
            .nodes
            .iter()
            .any(|(_, n)| n.role() == gpui::Role::ListBoxOption && n.label() == Some("One"))
    );
    assert!(
        tree2
            .nodes
            .iter()
            .all(|(_, n)| n.label() != Some("Alpha") || n.role() != gpui::Role::ListBoxOption)
    );
}

#[gpui::test]
fn opens_below_when_full_height_fits_despite_more_room_above(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = (0..40).map(|i| format!("Row {i:02}").into()).collect();
    let window_size = size(px(640.), px(960.));
    let (mut visual, _host, _dir) = setup_with(cx, window_size, move |cx| {
        let mut h = SearchableHost::new(cx, options, Some(0));
        h.top = px(500.);
        h
    });

    open_by_click(&mut visual, "choice");
    let trigger = visual.debug_bounds("choice").expect("trigger bounds");
    let room_above = trigger.top();
    let room_below = window_size.height - trigger.bottom();
    assert!(
        room_above > room_below,
        "test setup requires more room above ({room_above:?}) than below ({room_below:?})"
    );
    let visible_rows: Vec<_> = (0..40)
        .filter_map(|i| visual.debug_bounds(Box::leak(format!("PICKER-ROW-{i}").into_boxed_str())))
        .collect();
    let first = visible_rows.first().expect("first visible row");
    let last = visible_rows.last().expect("last visible row");
    assert!(
        first.top() >= trigger.bottom(),
        "popup must open below when its full height fits there: first={first:?}, trigger={trigger:?}"
    );
    assert!(
        last.bottom() <= window_size.height,
        "popup must stay inside the viewport: last={last:?}, window={window_size:?}"
    );
}

#[gpui::test]
fn filtering_to_one_row_while_above_keeps_popup_above_next_to_trigger(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = (0..40).map(|i| format!("Row {i:02}").into()).collect();
    let window_size = size(px(640.), px(480.));
    let (mut visual, _host, _dir) = setup_with(cx, window_size, move |cx| {
        let mut h = SearchableHost::new(cx, options, Some(0));
        h.top = px(430.);
        h
    });

    open_by_click(&mut visual, "choice");
    let trigger = visual.debug_bounds("choice").expect("trigger bounds");
    let initial_rows: Vec<_> = (0..40)
        .filter_map(|i| visual.debug_bounds(Box::leak(format!("PICKER-ROW-{i}").into_boxed_str())))
        .collect();
    let initial_last = initial_rows.last().expect("last visible row above");
    assert!(
        initial_last.bottom() <= trigger.top(),
        "popup must start above trigger: last={initial_last:?}, trigger={trigger:?}"
    );

    type_text(&mut visual, "27");
    let row0 = visual.debug_bounds("PICKER-ROW-0").expect("filtered row 0");
    assert!(
        visual.debug_bounds("PICKER-ROW-1").is_none(),
        "query must leave exactly one row"
    );
    assert!(
        row0.bottom() <= trigger.top(),
        "filtered popup must stay above trigger: row0={row0:?}, trigger={trigger:?}"
    );
    let rem = visual.update(|w, _| w.rem_size());
    let gap = trigger.top() - row0.bottom();
    assert!(
        gap <= rem * 1.5,
        "filtered popup must stay next to trigger (gap={gap:?}, rem={rem:?})"
    );
}

#[gpui::test]
fn closing_window_while_open_reports_highlight_none_once(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = vec!["Alpha".into(), "Beta".into(), "Gamma".into()];
    let (mut visual, host, _dir) = setup_with(cx, size(px(640.), px(480.)), move |cx| {
        SearchableHost::new(cx, options, Some(0))
    });
    let events = host.read_with(&visual, |h, _| h.events.clone());

    open_by_click(&mut visual, "choice");
    events.borrow_mut().clear();
    visual.update(|w, _| w.remove_window());
    cx.run_until_parked();

    let recorded = events.borrow();
    assert_eq!(
        recorded.last(),
        Some(&Event::Highlight(None)),
        "closing window while open must end with Highlight(None): {recorded:?}"
    );
    assert_eq!(
        recorded
            .iter()
            .filter(|e| **e == Event::Highlight(None))
            .count(),
        1,
        "closing window while open must report Highlight(None) once: {recorded:?}"
    );
}

#[gpui::test]
fn disabled_dropdown_cannot_open_and_toolbar_skips_disabled_member(cx: &mut TestAppContext) {
    let options: Vec<SharedString> = vec!["Alpha".into(), "Beta".into()];
    let (mut dis_visual, _dis_host, _dis_dir) =
        setup_with(cx, size(px(640.), px(480.)), move |cx| {
            let mut h = SearchableHost::new(cx, options, Some(0));
            h.disabled = true;
            h
        });
    let dis_trigger = dis_visual.debug_bounds("choice").expect("disabled trigger");
    dis_visual.simulate_click(dis_trigger.center(), Modifiers::default());
    pump_frames(&mut dis_visual, 2);
    assert!(
        dis_visual.debug_bounds("PICKER-ROW-0").is_none(),
        "disabled searchable dropdown must not open on click"
    );

    struct ToolbarHost {
        root: FocusHandle,
        before: FocusHandle,
        after: FocusHandle,
    }
    impl Render for ToolbarHost {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            v_flex()
                .size_full()
                .key_context("ToolbarHost")
                .track_focus(&self.root)
                .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
                .on_action(|_: &PrevStop, window, cx| window.focus_prev(cx))
                .child(
                    Button::new("tb-before", "Before")
                        .with_focus_handle(self.before.clone())
                        .on_click(|_, _| {}),
                )
                .child(
                    Toolbar::new("tb")
                        .child(
                            Dropdown::new(
                                "dd-enabled",
                                "Enabled",
                                vec!["A".into(), "B".into()],
                                Some(0),
                            )
                            .searchable()
                            .on_select(|_, _, _| {}),
                        )
                        .child(
                            Dropdown::new(
                                "dd-disabled",
                                "Disabled",
                                vec!["X".into(), "Y".into()],
                                Some(0),
                            )
                            .searchable()
                            .disabled(true)
                            .on_select(|_, _, _| {}),
                        ),
                )
                .child(
                    Button::new("tb-after", "After")
                        .with_focus_handle(self.after.clone())
                        .on_click(|_, _| {}),
                )
        }
    }

    cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
        cx.bind_keys([
            KeyBinding::new("tab", NextStop, Some("ToolbarHost")),
            KeyBinding::new("shift-tab", PrevStop, Some("ToolbarHost")),
        ]);
    });
    let handles = Rc::new(RefCell::new(None));
    let slot = handles.clone();
    let window = cx.open_window(size(px(640.), px(480.)), move |_, cx| {
        let root = cx.focus_handle();
        let before = cx.focus_handle().tab_stop(true);
        let after = cx.focus_handle().tab_stop(true);
        *slot.borrow_mut() = Some((before.clone(), after.clone()));
        ToolbarHost {
            root,
            before,
            after,
        }
    });
    let (before, after) = handles.borrow_mut().take().unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    pump_frames(&mut visual, 2);

    visual.update(|w, cx| w.focus(&before, cx));
    pump_frames(&mut visual, 1);
    press_key(&mut visual, "tab");
    press_key(&mut visual, "space");
    assert!(
        visual.debug_bounds("PICKER-ROW-0").is_some(),
        "enabled searchable dropdown in toolbar opens on Space"
    );
    press_key(&mut visual, "escape");
    assert!(
        visual.debug_bounds("PICKER-ROW-0").is_none(),
        "Escape closes searchable dropdown popup"
    );
    press_key(&mut visual, "tab");
    assert_eq!(
        visual.update(|w, cx| w.focused(cx)),
        Some(after),
        "Tab skips trailing disabled searchable dropdown"
    );
}
