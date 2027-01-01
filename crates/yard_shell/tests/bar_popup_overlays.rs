use gpui::{
    App, AppContext, Bounds, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Point, Render, Size,
    Styled, TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use std::{cell::Cell, rc::Rc};
use yard_shell::{Bar, Click, End, Extension, Item, Side};
use yard_test::press_key;
use yard_ui::{CheckState, Checkbox, IconName, Menu, ModalView};

struct Panel {
    focus: FocusHandle,
}

impl Panel {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
        }
    }
}

impl EventEmitter<DismissEvent> for Panel {}
impl ModalView for Panel {}

impl Focusable for Panel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "panel".into())
            .track_focus(&self.focus)
            .w(px(321.))
            .h(px(201.))
            .flex_shrink_0()
    }
}

struct Body {
    focus: FocusHandle,
    changes: usize,
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = cx.entity();
        div()
            .size_full()
            .flex()
            .justify_center()
            .items_center()
            .child(
                Checkbox::new("wrap", "Wrap lines", CheckState::Unchecked)
                    .with_focus_handle(self.focus.clone())
                    .on_change(move |_, _, cx| body.update(cx, |body, _| body.changes += 1)),
            )
    }
}

fn register_popup(
    cx: &mut App,
    ext: &Extension,
    id: &'static str,
    build: impl Fn(&mut Window, &mut App) -> Entity<Panel> + 'static,
) {
    ext.register_item(
        cx,
        Item::new(id)
            .icon(IconName::Check.into())
            .tooltip(id)
            .on_click(Click::popup(move |window, cx| build(window, cx).into())),
    );
}

async fn setup(
    cx: &mut TestAppContext,
    configure: impl FnOnce(&mut App, &Extension),
) -> (VisualTestContext, Entity<Body>, Extension) {
    let (body, ext) = cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_shell::configure_bars(cx, yard_shell::Bars::default());
        let ext = Extension::new(cx, "probe").unwrap();
        let body = cx.new(|cx| Body {
            focus: cx.focus_handle().tab_stop(true),
            changes: 0,
        });
        let view = body.clone();
        ext.register(cx, "probe.body", &[], move |_, _, _, _| view.clone().into());
        ext.place_root(cx, "tabs", "yard.tabs");
        ext.place(cx, "pane", "probe.body", "tabs", "children");
        configure(cx, &ext);
        (body, ext)
    });
    let window = cx
        .update(|cx| cx.open_window(Default::default(), yard_shell::new_shell))
        .await
        .unwrap();
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(size(px(920.), px(640.)));
    draw(&mut visual);
    (visual, body, ext)
}

fn draw(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

#[track_caller]
fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    let Some(bounds) = visual.debug_bounds(selector) else {
        panic!("{selector} was not drawn");
    };
    bounds
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = bounds(visual, selector).center();
    visual.simulate_click(at, Default::default());
    draw(visual);
}

fn focused(visual: &mut VisualTestContext) -> FocusHandle {
    visual
        .update(|window, cx| window.focused(cx))
        .expect("focused control")
}

#[gpui::test]
async fn context_menu_opened_by_the_factory_wins_and_receives_keys(cx: &mut TestAppContext) {
    let ran = Rc::new(Cell::new(false));
    let selected = ran.clone();
    let discarded = Rc::new(Cell::new(None));
    let slot = discarded.clone();
    let (mut visual, _, _) = setup(cx, |cx, ext| {
        let menu = ext.clone();
        register_popup(cx, ext, "first", move |window, cx| {
            let selected = selected.clone();
            menu.show_context_menu(
                window,
                cx,
                point(px(200.), px(200.)),
                Menu::new("factory").entry("Run", move |_, _| selected.set(true)),
            );
            let panel = cx.new(Panel::new);
            slot.set(Some(panel.downgrade()));
            panel
        });
    })
    .await;
    click(&mut visual, "yard-item-first");
    bounds(&mut visual, "menu-surface");
    assert!(visual.debug_bounds("yard-popup-first").is_none());
    assert!(discarded.take().unwrap().upgrade().is_none());
    press_key(&mut visual, "down");
    press_key(&mut visual, "enter");
    draw(&mut visual);
    assert!(ran.get());
    assert!(visual.debug_bounds("menu-surface").is_none());
    assert!(visual.debug_bounds("yard-popup-first").is_none());
}

#[gpui::test]
async fn modal_opened_by_the_factory_keeps_focus_and_suppresses_the_popup(cx: &mut TestAppContext) {
    let modal = cx.update(|cx| cx.focus_handle());
    let handle = modal.clone();
    let (mut visual, _, _) = setup(cx, |cx, ext| {
        let host = ext.clone();
        register_popup(cx, ext, "first", move |window, cx| {
            let focus = handle.clone();
            host.toggle_modal::<Panel>(window, cx, move |_, _| Panel { focus });
            cx.new(Panel::new)
        });
    })
    .await;
    click(&mut visual, "yard-item-first");
    bounds(&mut visual, "panel");
    assert!(visual.debug_bounds("yard-popup-first").is_none());
    assert_eq!(focused(&mut visual), modal);
    press_key(&mut visual, "escape");
    draw(&mut visual);
    assert!(visual.debug_bounds("panel").is_none());
    assert!(visual.debug_bounds("yard-popup-first").is_none());
}

#[gpui::test]
async fn late_dismissal_leaves_the_replacement_open_and_focused(cx: &mut TestAppContext) {
    let old = cx.new(Panel::new);
    let first = old.clone();
    let replacement = cx.update(|cx| cx.focus_handle());
    let second = replacement.clone();
    let (mut visual, _, _) = setup(cx, |cx, ext| {
        register_popup(cx, ext, "first", move |_, _| first.clone());
        register_popup(cx, ext, "second", move |_, cx| {
            cx.new(|_| Panel {
                focus: second.clone(),
            })
        });
    })
    .await;
    click(&mut visual, "yard-item-first");
    bounds(&mut visual, "yard-popup-first");
    assert_eq!(
        focused(&mut visual),
        old.read_with(cx, |panel, _| panel.focus.clone())
    );
    click(&mut visual, "yard-item-second");
    assert!(visual.debug_bounds("yard-popup-first").is_none());
    bounds(&mut visual, "yard-popup-second");
    assert_eq!(focused(&mut visual), replacement);
    old.update(cx, |_, cx| cx.emit(DismissEvent));
    draw(&mut visual);
    bounds(&mut visual, "yard-popup-second");
    assert_eq!(focused(&mut visual), replacement);
}

#[gpui::test]
async fn outside_press_closes_the_popup_and_activates_the_body_checkbox_once(
    cx: &mut TestAppContext,
) {
    let (mut visual, body, _) = setup(cx, |cx, ext| {
        register_popup(cx, ext, "first", |_, cx| cx.new(Panel::new));
    })
    .await;
    click(&mut visual, "yard-item-first");
    let popup = bounds(&mut visual, "yard-popup-first");
    let at = bounds(&mut visual, "checkbox-indicator").center();
    assert!(!popup.contains(&at));
    visual.simulate_mouse_down(at, MouseButton::Left, Default::default());
    draw(&mut visual);
    assert!(visual.debug_bounds("yard-popup-first").is_none());
    visual.simulate_mouse_up(at, MouseButton::Left, Default::default());
    draw(&mut visual);
    let (changes, checkbox) = body.read_with(cx, |body, _| (body.changes, body.focus.clone()));
    assert_eq!(changes, 1);
    assert_eq!(focused(&mut visual), checkbox);
}

#[gpui::test]
async fn popup_origins_follow_each_bar_in_roomy_and_tight_windows(cx: &mut TestAppContext) {
    let (mut visual, _, ext) = setup(cx, |cx, ext| {
        register_popup(cx, ext, "anchor", |_, cx| cx.new(Panel::new));
    })
    .await;
    type Origin = fn(Bounds<Pixels>, Size<Pixels>) -> Point<Pixels>;
    let cases: [(Bar, Origin); 9] = [
        (Bar::Title(Side::Left), |item, _| item.bottom_left()),
        (Bar::Title(Side::Center), |item, popup| {
            point(item.center().x - popup.width / 2., item.bottom())
        }),
        (Bar::Title(Side::Right), |item, popup| {
            point(item.right() - popup.width, item.bottom())
        }),
        (Bar::Status(Side::Left), |item, popup| {
            point(item.left(), item.top() - popup.height)
        }),
        (Bar::Status(Side::Center), |item, popup| {
            point(
                item.center().x - popup.width / 2.,
                item.top() - popup.height,
            )
        }),
        (Bar::Status(Side::Right), |item, popup| {
            point(item.right() - popup.width, item.top() - popup.height)
        }),
        (Bar::Activity(End::Top), |item, _| item.top_right()),
        (Bar::Activity(End::Bottom), |item, popup| {
            point(item.right(), item.bottom() - popup.height)
        }),
        (Bar::tabs("tabs"), |item, popup| {
            point(item.right() - popup.width, item.bottom())
        }),
    ];
    for scale in [1., 1.25] {
        visual.simulate_scale_factor_change(scale);
        let tight = size(px(340.), px(220.));
        for viewport in [size(px(920.), px(640.)), tight] {
            visual.simulate_resize(viewport);
            let margin = visual.update(|window, _| {
                assert_eq!(window.scale_factor(), scale);
                assert_eq!(window.viewport_size(), viewport);
                window.rem_size() / 2.
            });
            for (bar, origin) in &cases {
                cx.update(|cx| ext.update_item(cx, "anchor", |item| item.at(bar.clone())));
                draw(&mut visual);
                click(&mut visual, "yard-item-anchor");
                let item = bounds(&mut visual, "yard-item-anchor");
                let popup = bounds(&mut visual, "yard-popup-anchor");
                let aligned = origin(item, popup.size);
                // The tab item keeps its right edge even inside the window margin.
                let x = if matches!(bar, Bar::Tabs(_)) {
                    aligned.x
                } else {
                    aligned
                        .x
                        .clamp(margin, viewport.width - margin - popup.size.width)
                };
                let y = aligned
                    .y
                    .clamp(margin, viewport.height - margin - popup.size.height);
                if viewport == tight {
                    assert_ne!(point(x, y), aligned, "{bar:?} must move inward");
                }
                let expected =
                    visual.update(|window, _| window.pixel_snap_point(point(x.round(), y.round())));
                assert_eq!(
                    popup.origin, expected,
                    "{bar:?} at {scale}x in {viewport:?}"
                );
                press_key(&mut visual, "escape");
                draw(&mut visual);
                assert!(visual.debug_bounds("yard-popup-anchor").is_none());
            }
        }
    }
}
