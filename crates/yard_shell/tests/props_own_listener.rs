//! YARD#148: props are delivered after the current update ends, with the
//! node's latest props, so a component may change its own props from its own
//! `cx.listener` (`docs/src/building/extensions/layout-and-components.md`,
//! the `set_props` bullets).

use gpui::{
    InteractiveElement, IntoElement, StatefulInteractiveElement, Styled, TestAppContext, px,
};
use serde_json::json;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use yard_shell as shell;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct CardProps {
    title: String,
    tint: String,
    count: u32,
}

impl CardProps {
    fn new(title: &str, tint: &str, count: u32) -> Self {
        Self {
            title: title.into(),
            tint: tint.into(),
            count,
        }
    }
}

/// Every `PropsView::set_props` call, as (node, props), in order.
type Told = Rc<RefCell<Vec<(String, CardProps)>>>;
/// The node of every view the factory made, in order.
type Created = Rc<RefCell<Vec<String>>>;
/// The view made for each node.
type Views = Rc<RefCell<BTreeMap<String, gpui::WeakEntity<Card>>>>;
/// What a card's click does: it gets the card's own node, inside the card's
/// own `cx.listener`.
type Act = Rc<dyn Fn(&str, &mut gpui::Window, &mut gpui::App)>;
type OnClick = Rc<RefCell<Option<Act>>>;
/// How many times each node's view was notified.
type Notified = Rc<RefCell<BTreeMap<String, usize>>>;

struct Card {
    node: String,
    props: CardProps,
    told: Told,
    on_click: OnClick,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let selector = format!("CARD-{}", self.node);
        gpui::div()
            .id(gpui::SharedString::from(self.node.clone()))
            .debug_selector(move || selector)
            .size_full()
            .on_click(cx.listener(|card, _, window, cx| {
                let act = card.on_click.borrow().clone();
                if let Some(act) = act {
                    act(&card.node, window, cx);
                }
            }))
    }
}

impl shell::PropsView<CardProps> for Card {
    fn set_props(&mut self, props: CardProps, _: &mut gpui::Context<Self>) {
        self.told
            .borrow_mut()
            .push((self.node.clone(), props.clone()));
        self.props = props;
    }
}

struct Fixture {
    host: shell::Extension,
    told: Told,
    created: Created,
    views: Views,
    on_click: OnClick,
    notified: Notified,
    window: gpui::WindowHandle<shell::Shell>,
}

impl Fixture {
    fn new(app: &mut TestAppContext) -> Self {
        let told = Told::default();
        let created = Created::default();
        let views = Views::default();
        let on_click = OnClick::default();
        let host = app.update(|cx| {
            yard_ui::init(cx);
            let host = shell::Extension::new(cx, "tour").unwrap();
            let told = told.clone();
            let created = created.clone();
            let views = views.clone();
            let on_click = on_click.clone();
            host.register_with_props::<CardProps, Card>(
                cx,
                "tour.card",
                &[],
                move |props, node, _, _, cx| {
                    created.borrow_mut().push(node.to_string());
                    views
                        .borrow_mut()
                        .insert(node.to_string(), cx.weak_entity());
                    Card {
                        node: node.to_string(),
                        props,
                        told: told.clone(),
                        on_click: on_click.clone(),
                    }
                },
            );
            host.place_root(cx, "root", "yard.row");
            host.place_with_props(
                cx,
                "alpha",
                "tour.card",
                "root",
                "children",
                json!({"title": "Alpha", "tint": "accent"}),
            );
            host.place(cx, "beta", "tour.card", "root", "children");
            // A named layout that changes the props of a node it keeps.
            host.named_layout(cx, "tour.named", |layout| {
                layout.set_props("alpha", json!({"title": "Named"}));
            });
            host
        });
        let window = {
            let __yard_open = app.update(|cx| {
                cx.open_window(
                    gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(900.), px(600.)),
                        ))),
                        ..Default::default()
                    },
                    shell::new_shell,
                )
            });
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            app.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            app.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        let fixture = Self {
            host,
            told,
            created,
            views,
            on_click,
            notified: Notified::default(),
            window,
        };
        fixture.draw(app);
        assert_eq!(*fixture.created.borrow(), ["alpha", "beta"]);
        // Count every notification of the two views from here on.
        for node in ["alpha", "beta"] {
            let entity = fixture.view(node);
            let notified = fixture.notified.clone();
            app.update(|cx| {
                cx.observe(&entity, move |_, _| {
                    *notified.borrow_mut().entry(node.to_string()).or_default() += 1;
                })
                .detach();
            });
        }
        fixture
    }

    fn draw(&self, app: &mut TestAppContext) {
        gpui::AnyWindowHandle::from(self.window)
            .update(app, |_, window, cx| {
                let _ = window.draw(cx);
            })
            .unwrap();
    }

    fn view(&self, node: &str) -> gpui::Entity<Card> {
        self.views.borrow()[node]
            .upgrade()
            .unwrap_or_else(|| panic!("the view of {node} is gone"))
    }

    /// Sets what a click on a card does, inside that card's own listener.
    fn on_click(&self, act: impl Fn(&str, &mut gpui::Window, &mut gpui::App) + 'static) {
        *self.on_click.borrow_mut() = Some(Rc::new(act));
    }

    /// Clicks the card of `node`, which runs the card's own `cx.listener`.
    fn click(&self, app: &mut TestAppContext, node: &'static str) {
        let mut visual = gpui::VisualTestContext::from_window(self.window.into(), app);
        let bounds = visual
            .debug_bounds(Box::leak(format!("CARD-{node}").into_boxed_str()))
            .unwrap_or_else(|| panic!("the card of {node} is not drawn"));
        visual.simulate_click(bounds.center(), gpui::Modifiers::default());
        visual.run_until_parked();
        self.draw(app);
    }

    fn drawn(&self, app: &mut TestAppContext, node: &'static str) -> bool {
        let mut visual = gpui::VisualTestContext::from_window(self.window.into(), app);
        visual
            .debug_bounds(Box::leak(format!("CARD-{node}").into_boxed_str()))
            .is_some()
    }

    fn told(&self, node: &str) -> Vec<CardProps> {
        self.told
            .borrow()
            .iter()
            .filter(|(name, _)| name == node)
            .map(|(_, props)| props.clone())
            .collect()
    }

    fn notified(&self, node: &str) -> usize {
        self.notified.borrow().get(node).copied().unwrap_or(0)
    }

    fn props_of(&self, app: &mut TestAppContext, node: &str) -> CardProps {
        let view = self.view(node);
        app.update(|cx| view.read(cx).props.clone())
    }
}

// Fails before the fix: `run_op` calls the teller at once, the teller updates
// the view that is running its listener, and GPUI panics.
#[gpui::test]
fn a_component_sets_its_own_props_from_its_own_listener(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let fixture = Fixture::new(&mut app);
    let entity = fixture.view("alpha").entity_id();
    let host = fixture.host.clone();
    fixture.on_click(move |node, window, cx| {
        host.set_props(window, cx, node, json!({"title": "Clicked", "count": 1}));
    });
    fixture.click(&mut app, "alpha");
    // `PropsView::set_props` ran exactly once, with the new merged props.
    let clicked = CardProps::new("Clicked", "accent", 1);
    assert_eq!(
        *fixture.told.borrow(),
        [("alpha".to_string(), clicked.clone())]
    );
    assert_eq!(fixture.props_of(&mut app, "alpha"), clicked);
    // The existing view was notified, not created again.
    assert!(
        fixture.notified("alpha") >= 1,
        "alpha's view was not notified"
    );
    assert_eq!(fixture.notified("beta"), 0);
    assert_eq!(*fixture.created.borrow(), ["alpha", "beta"]);
    assert_eq!(fixture.view("alpha").entity_id(), entity);
    assert_eq!(
        gpui::AnyWindowHandle::from(fixture.window)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        1
    );
    // The listener still works afterwards: each applied change arrives once.
    fixture.click(&mut app, "alpha");
    assert_eq!(fixture.told("alpha"), [clicked.clone(), clicked]);
    assert_eq!(*fixture.created.borrow(), ["alpha", "beta"]);
}

// A listener of one component may also set the props of another node; both
// arrive after the update, once each.
// Fails before the fix: setting its own props in the listener panics.
#[gpui::test]
fn a_listener_sets_its_own_and_another_nodes_props(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let fixture = Fixture::new(&mut app);
    let host = fixture.host.clone();
    fixture.on_click(move |node, window, cx| {
        host.set_props(window, cx, "beta", json!({"title": "Beta"}));
        host.set_props(window, cx, node, json!({"count": 5}));
    });
    fixture.click(&mut app, "alpha");
    assert_eq!(
        fixture.told("alpha"),
        [CardProps::new("Alpha", "accent", 5)]
    );
    assert_eq!(fixture.told("beta"), [CardProps::new("Beta", "", 0)]);
    assert_eq!(fixture.told.borrow().len(), 2);
    assert_eq!(*fixture.created.borrow(), ["alpha", "beta"]);
}

// The contract: the shell tells the view "after the current update ends, with
// the node's latest props", and the view "gets each applied change once". So
// two applied `set_props` in one update are two calls, and both carry the
// latest props: the props between the two calls are never delivered.
//
// Fails before the fix: the first call delivers the props as they were
// between the two `set_props`.
#[gpui::test]
fn two_set_props_in_one_update_deliver_the_latest_props(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let fixture = Fixture::new(&mut app);
    gpui::AnyWindowHandle::from(fixture.window)
        .update(&mut app, |_, window, cx| {
            fixture.host.set_props(
                window,
                cx,
                "alpha",
                json!({"title": "One", "tint": "warning"}),
            );
            fixture
                .host
                .set_props(window, cx, "alpha", json!({"title": "Two", "count": 2}));
            // Nothing is delivered while the update still runs.
            assert!(
                fixture.told.borrow().is_empty(),
                "props were delivered before the update ended: {:?}",
                fixture.told.borrow()
            );
        })
        .unwrap();
    let latest = CardProps::new("Two", "warning", 2);
    assert_eq!(fixture.told("alpha").last(), Some(&latest));
    assert_eq!(fixture.told("alpha"), [latest.clone(), latest.clone()]);
    assert_eq!(fixture.props_of(&mut app, "alpha"), latest);
    assert!(fixture.notified("alpha") >= 1);
    assert_eq!(*fixture.created.borrow(), ["alpha", "beta"]);
    assert_eq!(
        gpui::AnyWindowHandle::from(fixture.window)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        2
    );
}

// The same from the component's own listener.
// Fails before the fix: the first `set_props` in the listener panics.
#[gpui::test]
fn two_own_set_props_in_one_listener_deliver_the_latest_props(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let fixture = Fixture::new(&mut app);
    let host = fixture.host.clone();
    fixture.on_click(move |node, window, cx| {
        host.set_props(window, cx, node, json!({"title": "One", "tint": "warning"}));
        host.set_props(window, cx, node, json!({"title": "Two", "count": 2}));
    });
    fixture.click(&mut app, "alpha");
    let latest = CardProps::new("Two", "warning", 2);
    assert_eq!(fixture.told("alpha"), [latest.clone(), latest.clone()]);
    assert_eq!(fixture.props_of(&mut app, "alpha"), latest);
    assert_eq!(*fixture.created.borrow(), ["alpha", "beta"]);
}

// "A node removed before then gets nothing."
// Fails before the fix: the props are delivered at once, before the remove.
#[gpui::test]
fn set_props_then_remove_in_one_update_delivers_nothing(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let fixture = Fixture::new(&mut app);
    gpui::AnyWindowHandle::from(fixture.window)
        .update(&mut app, |_, window, cx| {
            fixture
                .host
                .set_props(window, cx, "alpha", json!({"title": "Gone"}));
            fixture.host.remove(window, cx, "alpha");
        })
        .unwrap();
    assert!(
        fixture.told.borrow().is_empty(),
        "a removed node was told its props: {:?}",
        fixture.told.borrow()
    );
    assert_eq!(fixture.notified("alpha"), 0);
    fixture.draw(&mut app);
    assert!(!fixture.drawn(&mut app, "alpha"));
    assert!(fixture.drawn(&mut app, "beta"));
    assert_eq!(*fixture.created.borrow(), ["alpha", "beta"]);
    // The node left behind still gets its own changes.
    gpui::AnyWindowHandle::from(fixture.window)
        .update(&mut app, |_, window, cx| {
            fixture
                .host
                .set_props(window, cx, "beta", json!({"count": 3}))
        })
        .unwrap();
    assert_eq!(
        *fixture.told.borrow(),
        [("beta".to_string(), CardProps::new("", "", 3))]
    );
}

// The same from the component's own listener: it sets its props, then removes
// itself.
// Fails before the fix: the `set_props` in the listener panics.
#[gpui::test]
fn own_set_props_then_own_remove_in_one_listener_delivers_nothing(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let fixture = Fixture::new(&mut app);
    let host = fixture.host.clone();
    fixture.on_click(move |node, window, cx| {
        host.set_props(window, cx, node, json!({"title": "Gone"}));
        host.remove(window, cx, node);
    });
    fixture.click(&mut app, "alpha");
    assert!(
        fixture.told.borrow().is_empty(),
        "a removed node was told its props: {:?}",
        fixture.told.borrow()
    );
    assert!(!fixture.drawn(&mut app, "alpha"));
    assert!(fixture.drawn(&mut app, "beta"));
    assert_eq!(*fixture.created.borrow(), ["alpha", "beta"]);
}

// "Showing and resetting a layout deliver props the same way."
// Fails before the fix: `show_layout` calls the teller of the view that is
// running its listener, and GPUI panics.
#[gpui::test]
fn a_component_shows_a_layout_from_its_own_listener(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let fixture = Fixture::new(&mut app);
    let entity = fixture.view("alpha").entity_id();
    let host = fixture.host.clone();
    fixture.on_click(move |_, window, cx| host.show_layout(window, cx, "tour.named"));
    fixture.click(&mut app, "alpha");
    // The kept view is told the named layout's props once.
    let named = CardProps::new("Named", "accent", 0);
    assert_eq!(
        *fixture.told.borrow(),
        [("alpha".to_string(), named.clone())]
    );
    assert_eq!(fixture.props_of(&mut app, "alpha"), named);
    assert!(
        fixture.notified("alpha") >= 1,
        "alpha's view was not notified"
    );
    assert_eq!(*fixture.created.borrow(), ["alpha", "beta"]);
    assert_eq!(fixture.view("alpha").entity_id(), entity);
    // And back, again from its own listener.
    let host = fixture.host.clone();
    fixture.on_click(move |_, window, cx| host.show_layout(window, cx, "yard.default"));
    fixture.click(&mut app, "alpha");
    assert_eq!(
        fixture.told("alpha"),
        [named, CardProps::new("Alpha", "accent", 0)]
    );
    assert!(fixture.told("beta").is_empty());
    assert_eq!(*fixture.created.borrow(), ["alpha", "beta"]);
}

// Fails before the fix: `reset_layout` calls the teller of the view that is
// running its listener, and GPUI panics.
#[gpui::test]
fn a_component_resets_the_layout_from_its_own_listener(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let fixture = Fixture::new(&mut app);
    let entity = fixture.view("alpha").entity_id();
    gpui::AnyWindowHandle::from(fixture.window)
        .update(&mut app, |_, window, cx| {
            fixture
                .host
                .set_props(window, cx, "alpha", json!({"tint": "warning", "count": 4}));
        })
        .unwrap();
    assert_eq!(
        fixture.told("alpha"),
        [CardProps::new("Alpha", "warning", 4)]
    );
    fixture.told.borrow_mut().clear();
    let host = fixture.host.clone();
    fixture.on_click(move |_, window, cx| host.reset_layout(window, cx));
    fixture.click(&mut app, "alpha");
    // The kept view is told its default props once.
    let default = CardProps::new("Alpha", "accent", 0);
    assert_eq!(
        *fixture.told.borrow(),
        [("alpha".to_string(), default.clone())]
    );
    assert_eq!(fixture.props_of(&mut app, "alpha"), default);
    assert_eq!(*fixture.created.borrow(), ["alpha", "beta"]);
    assert_eq!(fixture.view("alpha").entity_id(), entity);
    assert_eq!(
        gpui::AnyWindowHandle::from(fixture.window)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        0
    );
}

// A reset right after an own `set_props`, in one listener: the node's latest
// props are its defaults, so no call carries the props that the reset dropped.
// Fails before the fix: the `set_props` in the listener panics.
#[gpui::test]
fn own_set_props_then_reset_in_one_listener_delivers_the_latest_props(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let fixture = Fixture::new(&mut app);
    let host = fixture.host.clone();
    fixture.on_click(move |node, window, cx| {
        host.set_props(window, cx, node, json!({"title": "Dropped"}));
        host.reset_layout(window, cx);
    });
    fixture.click(&mut app, "alpha");
    let default = CardProps::new("Alpha", "accent", 0);
    let told = fixture.told("alpha");
    assert!(
        told.iter().all(|props| props == &default),
        "props that the reset dropped were delivered: {told:?}"
    );
    assert_eq!(fixture.props_of(&mut app, "alpha"), default);
    assert_eq!(*fixture.created.borrow(), ["alpha", "beta"]);
    assert_eq!(
        gpui::AnyWindowHandle::from(fixture.window)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        0
    );
}
