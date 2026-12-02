use gpui::{
    AnyElement, App, AppContext, Bounds, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement, Pixels,
    Point, Render, StatefulInteractiveElement, Styled, TestAppContext, VisualTestContext, Window,
    div, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yard_ui::{ContextMenuExt, Menu, MenuButton, Popover};

gpui::actions!(context_menu_tests, [Rename]);

pub struct Card(pub FocusHandle);
impl EventEmitter<DismissEvent> for Card {}
impl Focusable for Card {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}
impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "popover-card".into())
            .track_focus(&self.0)
            .w(px(160.))
            .h(px(70.))
            .child("Preview")
    }
}

type Content = Box<dyn Fn(&Host, &mut Window, &mut Context<Host>) -> AnyElement>;

pub struct Host {
    pub root: FocusHandle,
    pub target: FocusHandle,
    pub outside: FocusHandle,
    pub outside_clicks: Rc<Cell<u32>>,
    pub hits: Rc<RefCell<Vec<&'static str>>>,
    content: Content,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let outside = self.outside.clone();
        let clicks = self.outside_clicks.clone();
        let content = (self.content)(self, window, cx);
        div()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .child(content)
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .right(px(12.))
                    .w(px(82.))
                    .h(px(28.))
                    .id("outside")
                    .debug_selector(|| "outside".into())
                    .track_focus(&outside)
                    .on_click(move |_, window, cx| {
                        outside.focus(window, cx);
                        clicks.set(clicks.get() + 1);
                    })
                    .child("Outside"),
            )
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

pub fn specimen(
    hits: Rc<RefCell<Vec<&'static str>>>,
    target: FocusHandle,
    secret: &'static str,
) -> Menu {
    let checked = hits.clone();
    Menu::new("file-actions")
        .header("File")
        .action("Rename", Box::new(Rename), Some(target))
        .separator()
        .action_disabled("Remove", Box::new(Rename), None, true)
        .check("Sort", true, move |_, _| checked.borrow_mut().push("sort"))
        .submenu("Share", |menu| {
            menu.entry("Mail", move |_, _| hits.borrow_mut().push("mail"))
        })
        .entry(secret, |_, _| {})
}

pub fn target(host: &Host, secret: &'static str) -> impl IntoElement {
    let focus = host.target.clone();
    let hits = host.hits.clone();
    let menu_hits = hits.clone();
    div()
        .id("context-target")
        .role(gpui::accesskit::Role::Button)
        .aria_label("Files")
        .debug_selector(|| "context-target".into())
        .absolute()
        .top(px(55.))
        .left(px(35.))
        .w(px(120.))
        .h(px(34.))
        .key_context("MenuTestTarget")
        .track_focus(&focus)
        .on_action(move |_: &Rename, _, _| hits.borrow_mut().push("rename"))
        .context_menu(move |_, _, _| specimen(menu_hits.clone(), focus.clone(), secret))
        .child("Files")
}

pub fn button(host: &Host) -> impl IntoElement {
    let hits = host.hits.clone();
    let target = host.target.clone();
    div()
        .absolute()
        .top(px(12.))
        .left(px(35.))
        .debug_selector(|| "menu-button-host".into())
        .child(
            MenuButton::new("menu-button", "Actions")
                .menu(move |_, _| specimen(hits.clone(), target.clone(), "Archive")),
        )
}

pub fn popover(card: Rc<RefCell<Option<Entity<Card>>>>) -> impl IntoElement {
    div()
        .absolute()
        .top(px(12.))
        .left(px(235.))
        .debug_selector(|| "popover-trigger-host".into())
        .child(Popover::new(
            "preview-popover",
            yard_ui::Button::new("preview-trigger", "Preview"),
            move |_, cx| {
                let entity = cx.new(|cx| Card(cx.focus_handle()));
                *card.borrow_mut() = Some(entity.clone());
                entity
            },
        ))
}

pub struct Fixture {
    pub visual: VisualTestContext,
    pub root: Entity<Host>,
}

impl Fixture {
    pub fn open(
        cx: &mut TestAppContext,
        content: impl Fn(&Host, &mut Window, &mut Context<Host>) -> AnyElement + 'static,
    ) -> Self {
        Self::open_sized(cx, size(px(430.), px(260.)), content)
    }

    pub fn open_sized(
        cx: &mut TestAppContext,
        viewport: gpui::Size<Pixels>,
        content: impl Fn(&Host, &mut Window, &mut Context<Host>) -> AnyElement + 'static,
    ) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            cx.bind_keys([gpui::KeyBinding::new("f2", Rename, Some("MenuTestTarget"))]);
        });
        let window = cx.open_window(viewport, |_, cx| Host {
            root: cx.focus_handle(),
            target: cx.focus_handle().tab_stop(true),
            outside: cx.focus_handle().tab_stop(true),
            hits: Rc::default(),
            outside_clicks: Rc::default(),
            content: Box::new(content),
        });
        let (root, target) = window
            .update(cx, |host, _, cx| (cx.entity(), host.target.clone()))
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            target.focus(window, cx);
        });
        let mut fixture = Self { visual, root };
        fixture.draw();
        fixture
    }

    pub fn draw(&mut self) {
        self.visual.run_until_parked();
        self.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.visual.run_until_parked();
    }

    pub fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = gpui::Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(gpui::KeyUpEvent { keystroke });
        self.draw();
    }

    pub fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} was not drawn"))
    }

    pub fn ring(&mut self, selector: &'static str) -> bool {
        let bounds = self.bounds(selector).dilate(px(4.));
        self.visual.update(|window, cx| {
            let color = yard_ui::palette(cx).border_focused;
            let scale = window.scale_factor();
            window.painted_quads().iter().any(|quad| {
                let quad_bounds = quad.bounds.map(|pixel| px(pixel.as_f32() / scale));
                quad.border_color == color
                    && quad.border_widths.top.as_f32() > 0.
                    && bounds.contains(&quad_bounds.origin)
                    && bounds.contains(&quad_bounds.bottom_right())
            })
        })
    }

    pub fn click(&mut self, selector: &'static str) {
        let point = self.bounds(selector).center();
        self.visual.simulate_click(point, Modifiers::default());
        self.draw();
    }

    pub fn right_click(&mut self, point: Point<Pixels>, modifiers: Modifiers) {
        self.visual
            .simulate_mouse_down(point, MouseButton::Right, modifiers);
        self.visual
            .simulate_mouse_up(point, MouseButton::Right, modifiers);
        self.draw();
    }

    pub fn hover(&mut self, selector: &'static str) {
        let point = self.bounds(selector).center();
        self.visual
            .simulate_mouse_move(point, None, Modifiers::default());
        self.draw();
    }

    pub fn focus(&mut self, handle: &FocusHandle) {
        self.visual.update(|window, cx| handle.focus(window, cx));
        self.draw();
    }

    pub fn focused(&mut self) -> Option<FocusHandle> {
        self.visual.update(|window, cx| window.focused(cx))
    }
}
