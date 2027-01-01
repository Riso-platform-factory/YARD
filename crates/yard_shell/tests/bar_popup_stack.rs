use gpui::{
    App, AppContext, Bounds, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Global, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Render,
    ScrollDelta, ScrollEvent, Styled, TestAppContext, VisualTestContext, WeakEntity, Window,
    canvas, div, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Mutex,
};
use yard_shell::{Bar, Bars, Click, Extension, Item, Page, PageBars, Side};
use yard_test::{Trace, capture_trace, press_key};
use yard_ui::{Dropdown, Menu, ModalView, TextInput};

yard_test::install_before_main!();

const MENU: &str = "menu-surface";

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock_test() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn settle(visual: &mut VisualTestContext) {
    for _ in 0..3 {
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

fn draw_once(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn open_shell(cx: &mut TestAppContext) -> gpui::AnyWindowHandle {
    let task = cx.update(|cx| cx.open_window(Default::default(), yard_shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut()
        .take()
        .expect("shell window opened")
        .unwrap()
        .into()
}

fn focused(visual: &mut VisualTestContext) -> FocusHandle {
    visual
        .update(|window, cx| window.focused(cx))
        .expect("focused control")
}

struct ScrolledForm {
    input: Entity<TextInput>,
    dropdown: FocusHandle,
}

impl EventEmitter<DismissEvent> for ScrolledForm {}

impl Focusable for ScrolledForm {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for ScrolledForm {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .items_start()
            .w(px(280.))
            .gap(px(8.))
            .child(
                div()
                    .debug_selector(|| "field".into())
                    .w(px(220.))
                    .child(self.input.clone()),
            )
            .child(div().h(px(60.)).flex_shrink_0())
            .child(
                Dropdown::new(
                    "sort",
                    "Sort by",
                    vec!["Name".into(), "Date".into()],
                    Some(0),
                )
                .with_focus_handle(self.dropdown.clone())
                .on_select(|_, _, _| {}),
            )
            .child(div().h(px(260.)).flex_shrink_0())
    }
}

#[gpui::test]
async fn clicking_a_partially_scrolled_dropdown_keeps_the_bar_popup_and_draft(
    cx: &mut TestAppContext,
) {
    let _serial = lock_test();
    let opened: Rc<Cell<Option<WeakEntity<TextInput>>>> = Rc::new(Cell::new(None));
    let slot = opened.clone();
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, Bars::default());
        let ext = Extension::new(cx, "scrolled-form").unwrap();
        ext.place_root(cx, "root", "yard.row");
        ext.register_item(
            cx,
            Item::new("options")
                .at(Bar::Status(Side::Left))
                .text("Options")
                .on_click(Click::popup(move |window, cx| {
                    let input = cx.new(|cx| TextInput::new(window, cx));
                    let form = cx.new(|cx| ScrolledForm {
                        input: input.clone(),
                        dropdown: cx.focus_handle().tab_stop(true),
                    });
                    slot.set(Some(input.downgrade()));
                    form.into()
                })),
        );
    });
    let window = open_shell(cx);
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(640.), px(240.)));
    settle(&mut visual);

    let item = visual
        .debug_bounds("yard-item-options")
        .expect("Options item");
    visual.simulate_click(item.center(), Default::default());
    settle(&mut visual);

    let input = opened.take().expect("popup input opened");
    let popup = visual
        .debug_bounds("yard-popup-options")
        .expect("Options popup");
    let field_focus = cx.read(|cx| input.upgrade().unwrap().focus_handle(cx));
    assert!(visual.update(|window, _| field_focus.is_focused(window)));

    visual.simulate_input("draft");
    settle(&mut visual);
    assert_eq!(
        input
            .upgrade()
            .expect("input alive after typing")
            .read_with(cx, |input, _| input.text().to_owned()),
        "draft"
    );

    let dropdown_before = visual.debug_bounds("sort").expect("dropdown drawn");
    // Scroll until the dropdown's top edge is above the popup's top edge while the rest remains visible.
    let target_scroll = dropdown_before.top() - popup.top() + dropdown_before.size.height * 0.4;
    assert!(target_scroll > px(0.));
    visual.simulate_event(ScrollEvent {
        position: popup.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -target_scroll)),
        ..Default::default()
    });
    settle(&mut visual);

    let popup = visual
        .debug_bounds("yard-popup-options")
        .expect("popup stays open after scroll");
    let dropdown = visual
        .debug_bounds("sort")
        .expect("dropdown still drawn after scroll");
    assert!(
        dropdown.top() < popup.top(),
        "dropdown top edge must be cut off above the popup: dropdown={dropdown:?}, popup={popup:?}"
    );
    assert!(
        dropdown.bottom() > popup.top(),
        "lower part of dropdown must remain visible: dropdown={dropdown:?}, popup={popup:?}"
    );
    let visible = popup.intersect(&dropdown);
    assert!(
        visible.size.height > px(4.) && visible.size.width > px(4.),
        "visible slice of dropdown too small: {visible:?}"
    );

    visual.simulate_click(visible.center(), Default::default());
    settle(&mut visual);

    let mut failures = Vec::new();
    if visual.debug_bounds(MENU).is_none() {
        failures.push("dropdown menu did not open".to_owned());
    }
    if visual.debug_bounds("yard-popup-options").is_none() {
        failures.push("bar popup closed when opening a partially scrolled dropdown".to_owned());
    }
    match input.upgrade() {
        None => failures.push("popup view and its text field were dropped".to_owned()),
        Some(live_input) => {
            let text = live_input.read_with(cx, |input, _| input.text().to_owned());
            if text != "draft" {
                failures.push(format!("expected draft \"draft\", got {text:?}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "partially scrolled dropdown failures:\n{}",
        failures.join("\n")
    );
}

struct FieldPopup {
    input: Entity<TextInput>,
}

impl EventEmitter<DismissEvent> for FieldPopup {}

impl Focusable for FieldPopup {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for FieldPopup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(240.)).h(px(100.)).child(self.input.clone())
    }
}

struct TestModal(FocusHandle);

impl EventEmitter<DismissEvent> for TestModal {}
impl ModalView for TestModal {}

impl Focusable for TestModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl Render for TestModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("test-modal")
            .debug_selector(|| "test-modal".into())
            .track_focus(&self.0)
            .w(px(220.))
            .h(px(120.))
            .child("Modal")
    }
}

#[gpui::test]
async fn modal_opened_over_a_text_menu_returns_focus_to_the_bar_item_on_escape(
    cx: &mut TestAppContext,
) {
    let _serial = lock_test();
    let opened: Rc<Cell<Option<(FocusHandle, FocusHandle)>>> = Rc::new(Cell::new(None));
    let slot = opened.clone();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, Bars::default());
        let ext = Extension::new(cx, "modal-over-menu").unwrap();
        ext.place_root(cx, "root", "yard.row");
        ext.register_item(
            cx,
            Item::new("options")
                .at(Bar::Status(Side::Left))
                .text("Options")
                .on_click(Click::popup(move |window, cx| {
                    let item = window.focused(cx).expect("bar item focused on click");
                    let input = cx.new(|cx| TextInput::new(window, cx));
                    let field = input.focus_handle(cx);
                    slot.set(Some((item, field)));
                    cx.new(|_| FieldPopup { input }).into()
                })),
        );
        ext
    });
    let window = open_shell(cx);
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(920.), px(640.)));
    settle(&mut visual);

    let item_bounds = visual
        .debug_bounds("yard-item-options")
        .expect("Options item");
    visual.simulate_click(item_bounds.center(), Default::default());
    settle(&mut visual);

    let (item_focus, field_focus) = opened.take().expect("popup opened");
    assert_ne!(item_focus, field_focus);
    assert!(visual.debug_bounds("yard-popup-options").is_some());
    assert_eq!(focused(&mut visual), field_focus);

    press_key(&mut visual, "shift-f10");
    settle(&mut visual);
    assert!(
        visual.debug_bounds(MENU).is_some(),
        "shift-f10 must open the text menu"
    );
    assert!(
        visual.debug_bounds("yard-popup-options").is_some(),
        "opening the text menu must keep the bar popup open"
    );
    let menu_focus = focused(&mut visual);
    assert_ne!(menu_focus, field_focus, "text menu must have focus");
    assert_ne!(menu_focus, item_focus, "text menu must have focus");

    let modal_focus = cx.update(|cx| cx.focus_handle());
    let handle = modal_focus.clone();
    visual.update(|window, cx| {
        ext.toggle_modal(window, cx, move |_, _| TestModal(handle));
    });
    settle(&mut visual);
    assert!(
        visual.debug_bounds("test-modal").is_some(),
        "modal must be drawn"
    );
    assert_eq!(focused(&mut visual), modal_focus, "modal must have focus");
    assert!(visual.debug_bounds(MENU).is_none());
    assert!(visual.debug_bounds("yard-popup-options").is_none());

    press_key(&mut visual, "escape");
    settle(&mut visual);
    assert!(visual.debug_bounds("test-modal").is_none());
    assert_eq!(
        focused(&mut visual),
        item_focus,
        "closing the modal with Escape must return focus to the bar item"
    );
}

struct SimplePage;

impl Render for SimplePage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child("Page")
    }
}

#[gpui::test]
async fn withdrawing_a_page_claim_releases_its_popup_while_the_text_menu_stays_open(
    cx: &mut TestAppContext,
) {
    let _serial = lock_test();
    let opened = Rc::new(Cell::new(None));
    let slot = opened.clone();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, Bars::default());
        let ext = Extension::new(cx, "claim-withdraw").unwrap();
        ext.place_root(cx, "root", "yard.row");
        ext.register_page(cx, Page::new("p1").title("Page One"), |_, cx| {
            cx.new(|_| SimplePage).into()
        });
        ext
    });
    let window = open_shell(cx);
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(920.), px(640.)));
    visual.update(|window, cx| {
        ext.open_page(window, cx, "p1");
        ext.set_page_bars(
            window,
            cx,
            "p1",
            PageBars::new().status_bar([Item::new("note").text("Note").on_click(Click::popup(
                move |window, cx| {
                    let input = cx.new(|cx| TextInput::new(window, cx));
                    let field = input.focus_handle(cx);
                    let popup = cx.new(|_| FieldPopup { input });
                    slot.set(Some((popup.downgrade(), field)));
                    popup.into()
                },
            ))]),
        );
    });
    settle(&mut visual);

    let item_bounds = visual
        .debug_bounds("yard-item-note")
        .expect("page status item");
    visual.simulate_click(item_bounds.center(), Default::default());
    settle(&mut visual);

    let (weak_popup, field_focus) = opened.take().expect("page popup opened");
    assert!(weak_popup.upgrade().is_some());
    assert!(visual.debug_bounds("yard-popup-note").is_some());
    assert_eq!(focused(&mut visual), field_focus);

    press_key(&mut visual, "shift-f10");
    settle(&mut visual);
    assert!(
        visual.debug_bounds(MENU).is_some(),
        "shift-f10 must open the text menu"
    );
    assert!(
        visual.debug_bounds("yard-popup-note").is_some(),
        "opening the text menu must keep the page popup open"
    );
    assert_ne!(
        focused(&mut visual),
        field_focus,
        "text menu must have focus"
    );

    visual.update(|window, cx| {
        ext.set_page_bars(window, cx, "p1", PageBars::new());
    });
    for _ in 0..5 {
        settle(&mut visual);
    }

    assert!(visual.debug_bounds("yard-item-note").is_none());
    assert!(
        visual.debug_bounds("yard-popup-note").is_none(),
        "popup must no longer be drawn after its page claim is withdrawn"
    );
    assert!(
        weak_popup.upgrade().is_none(),
        "popup view must be released after its page claim is withdrawn even while the text menu is open"
    );
}

struct SmallPopup(FocusHandle);

impl EventEmitter<DismissEvent> for SmallPopup {}

impl Focusable for SmallPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl Render for SmallPopup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.0)
            .w(px(120.))
            .h(px(60.))
            .child("Small")
    }
}

struct RightPressBody {
    ext: Extension,
}

impl Render for RightPressBody {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let ext = self.ext.clone();
        div()
            .debug_selector(|| "capture-ctx-body".into())
            .size_full()
            .capture_any_mouse_down(move |event, window, cx| {
                if event.button == MouseButton::Right {
                    window.prevent_default();
                    ext.show_context_menu(
                        window,
                        cx,
                        event.position,
                        Menu::new("body-ctx").entry("Inspect", |_, _| {}),
                    );
                }
            })
            .child("Body")
    }
}

#[gpui::test]
async fn capture_listener_context_menu_on_outside_right_press_stays_open(cx: &mut TestAppContext) {
    let _serial = lock_test();
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, Bars::default());
        let ext = Extension::new(cx, "capture-ctx").unwrap();
        let body_ext = ext.clone();
        ext.register(cx, "capture-ctx.body", &[], move |_, _, _, cx| {
            let ext = body_ext.clone();
            cx.new(|_| RightPressBody { ext }).into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "pane", "capture-ctx.body", "root", "children");
        ext.register_item(
            cx,
            Item::new("note")
                .at(Bar::Status(Side::Left))
                .text("Note")
                .on_click(Click::popup(|_, cx| {
                    let focus = cx.focus_handle().tab_stop(true);
                    cx.new(|_| SmallPopup(focus)).into()
                })),
        );
    });
    let window = open_shell(cx);
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(920.), px(640.)));
    settle(&mut visual);

    let item = visual.debug_bounds("yard-item-note").expect("Note item");
    visual.simulate_click(item.center(), Default::default());
    settle(&mut visual);

    let popup = visual.debug_bounds("yard-popup-note").expect("Note popup");
    let body = visual
        .debug_bounds("capture-ctx-body")
        .expect("capture body must be drawn");
    let at = point(px(600.), px(300.));
    assert!(at.x > px(0.) && at.y > px(0.));
    assert!(body.contains(&at), "right press must land on the body");
    assert!(!popup.contains(&at));
    assert!(!item.contains(&at));

    visual.simulate_mouse_down(at, MouseButton::Right, Default::default());
    settle(&mut visual);

    assert!(
        visual.debug_bounds("yard-popup-note").is_none(),
        "bar popup must close on right press outside"
    );
    assert!(
        visual.debug_bounds(MENU).is_some(),
        "context menu opened by the body capture listener must stay open"
    );
}

#[derive(Default)]
struct FirstPopupPaint(Option<(gpui::Size<Pixels>, Bounds<Pixels>)>);
impl Global for FirstPopupPaint {}

struct MeasuredPopup(FocusHandle);

impl EventEmitter<DismissEvent> for MeasuredPopup {}

impl Focusable for MeasuredPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl Render for MeasuredPopup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("measured-popup")
            .track_focus(&self.0)
            .w(px(160.))
            .h(px(80.))
            .child(
                canvas(
                    |_, _, _| {},
                    |bounds, (), window, cx| {
                        cx.global_mut::<FirstPopupPaint>()
                            .0
                            .get_or_insert((window.viewport_size(), bounds));
                    },
                )
                .size_full(),
            )
    }
}

fn item_popup_close_reasons(trace: &Trace) -> Vec<String> {
    let groups = trace.groups();
    trace
        .lines()
        .into_iter()
        .filter(|line| {
            line.level == tracing::Level::DEBUG
                && line.target.starts_with("yard_shell")
                && line.message == "closed"
                && line.group.and_then(|id| {
                    groups
                        .iter()
                        .find(|group| group.id == id)
                        .map(|group| group.name.as_str())
                }) == Some("item-popup")
        })
        .map(|line| {
            line.fields
                .get("reason")
                .map(|value| value.trim_matches('"').to_owned())
                .unwrap_or_default()
        })
        .collect()
}

#[gpui::test]
async fn inactive_window_page_popup_follows_resize_and_reports_no_room(cx: &mut TestAppContext) {
    let _serial = lock_test();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, Bars::default());
        cx.set_global(FirstPopupPaint::default());
        let ext = Extension::new(cx, "inactive-window").unwrap();
        ext.place_root(cx, "root", "yard.row");
        ext.register_page(cx, Page::new("p1").title("Page One"), |_, cx| {
            cx.new(|_| SimplePage).into()
        });
        ext
    });
    let window_a = open_shell(cx);
    let mut visual_a = VisualTestContext::from_window(window_a, cx);
    visual_a.simulate_resize(size(px(1200.), px(900.)));
    visual_a.update(|window, cx| {
        window.activate_window();
        ext.open_page(window, cx, "p1");
        ext.set_page_bars(
            window,
            cx,
            "p1",
            PageBars::new().status_bar([Item::new("moved").text("Trigger").on_click(
                Click::popup(|_, cx| {
                    let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                    cx.new(|_| MeasuredPopup(focus)).into()
                }),
            )]),
        );
    });
    settle(&mut visual_a);

    let trigger_bounds = visual_a
        .debug_bounds("yard-item-moved")
        .expect("page center item");
    visual_a.simulate_click(trigger_bounds.center(), Default::default());
    settle(&mut visual_a);
    let old_item = visual_a
        .debug_bounds("yard-item-moved")
        .expect("item bounds before resize");
    let old_popup = visual_a
        .debug_bounds("yard-popup-moved")
        .expect("popup bounds before resize");

    let window_b = open_shell(cx);
    let mut visual_b = VisualTestContext::from_window(window_b, cx);
    visual_b.simulate_resize(size(px(1200.), px(900.)));
    visual_a.deactivate_window();
    visual_b.update(|window, _| window.activate_window());
    settle(&mut visual_b);
    draw_once(&mut visual_a);

    assert!(visual_b.update(|window, _| window.is_window_active()));
    assert!(!visual_a.update(|window, _| window.is_window_active()));
    assert!(visual_a.debug_bounds("yard-popup-moved").is_some());

    let mut failures = Vec::new();

    // (a) Resize window A in a roomy viewport while window B stays active.
    cx.update(|cx| cx.set_global(FirstPopupPaint::default()));
    cx.simulate_window_resize(window_a, size(px(900.), px(700.)));
    draw_once(&mut visual_a);
    let new_item = visual_a
        .debug_bounds("yard-item-moved")
        .expect("item bounds after resize");
    let first_paint = cx.read(|cx| cx.global::<FirstPopupPaint>().0);
    let margin = visual_a.update(|window, _| window.rem_size() / 2.);
    match first_paint {
        None => failures.push("resize: popup was not painted".to_owned()),
        Some((first_viewport, new_popup)) => {
            if first_viewport != size(px(900.), px(700.)) {
                failures.push(format!(
                    "resize: first paint viewport was {first_viewport:?}, expected 900x700"
                ));
            }
            if new_item.origin == old_item.origin {
                failures.push("resize precondition failed: item did not move".to_owned());
            }
            let expected_left = (new_item.center().x - new_popup.size.width / 2.)
                .clamp(margin, first_viewport.width - margin - new_popup.size.width);
            if new_popup.origin == old_popup.origin {
                failures.push(format!(
                    "resize: first popup paint stayed at old anchor {old_popup:?} instead of following {new_item:?}"
                ));
            } else {
                if (new_popup.left() - expected_left).abs() > px(1.) {
                    failures.push(format!(
                        "resize: first popup paint left {:?} did not match expected left {expected_left:?}",
                        new_popup.left()
                    ));
                }
                if (new_popup.bottom() - new_item.top()).abs() > px(1.) {
                    failures.push(format!(
                        "resize: first popup paint bottom {:?} did not match item top {:?}",
                        new_popup.bottom(),
                        new_item.top()
                    ));
                }
            }
        }
    }
    assert!(visual_b.update(|window, _| window.is_window_active()));
    assert!(!visual_a.update(|window, _| window.is_window_active()));

    // (b) Shrink window A below the popup margin threshold while window B stays active.
    let reasons = capture_trace(|trace| {
        cx.simulate_window_resize(window_a, size(px(16.), px(16.)));
        draw_once(&mut visual_a);
        settle(&mut visual_a);
        item_popup_close_reasons(trace)
    });
    if visual_a.debug_bounds("yard-popup-moved").is_some() {
        failures.push("no-room: popup stayed drawn after shrinking window A".to_owned());
    }
    if reasons != ["no-room"] {
        failures.push(format!(
            "no-room: expected item-popup close reason [\"no-room\"], got {reasons:?}"
        ));
    }

    assert!(
        failures.is_empty(),
        "inactive window page popup failures:\n{}",
        failures.join("\n")
    );
}
