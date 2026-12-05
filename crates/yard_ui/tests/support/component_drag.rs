use gpui::{
    AnyView, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Pixels, Point, Render, SharedString, Styled, Subscription,
    TestAppContext, VisualTestContext, Window, accesskit::TreeUpdate, div, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yard_ui::{
    Label,
    drag_drop::{
        ComponentDragSource, ComponentDropTarget, ComponentDropped, DragPayload, FileDropTarget,
        FilesDropped,
    },
};

pub const ITEM_ID: &str = "private-card-id-8831";
pub const TARGET_ID: &str = "private-destination-id-4921";
pub const PREVIEW_TEXT: &str = "private-preview-content-3764";
pub const TARGET_LABEL: &str = "private-destination-label-6133";
pub const KIND: &str = "card";
pub const REFUSAL: &str = "Destination is locked";

struct Card;
struct Attachment;

struct Preview;

impl Render for Preview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "component-preview".to_owned())
            .child(Label::new(PREVIEW_TEXT))
    }
}

struct Board {
    source: Entity<ComponentDragSource<Card>>,
    source_visible: Rc<Cell<bool>>,
    target: AnyView,
    destination_focus: FocusHandle,
}

pub enum Nesting {
    None,
    Component { matching: bool, refuses: bool },
    FileInside,
    FileOutside,
}

struct InnerSlot {
    content: AnyView,
    visible: Rc<Cell<bool>>,
}

impl Render for InnerSlot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(120.))
            .min_h(px(60.))
            .debug_selector(|| "inner-region".to_owned())
            .children(self.visible.get().then(|| self.content.clone()))
    }
}

impl Render for Board {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("component-drag-board")
            .size_full()
            .flex()
            .flex_col()
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "tab" {
                    window.focus_next(cx);
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .w(px(160.))
                    .h(px(80.))
                    .children(self.source_visible.get().then(|| self.source.clone())),
            )
            .child(
                div()
                    .id("destination-focus")
                    .track_focus(&self.destination_focus)
                    .w(px(160.))
                    .debug_selector(|| "target-region".to_owned())
                    .child(self.target.clone()),
            )
    }
}

type Delivery = (SharedString, SharedString);

pub struct Fixture {
    pub visual: VisualTestContext,
    pub target: Entity<ComponentDropTarget>,
    pub deliveries: Rc<RefCell<Vec<Delivery>>>,
    pub hover_allowed: Rc<Cell<bool>>,
    pub drop_allowed: Rc<Cell<bool>>,
    pub final_checks: Rc<Cell<usize>>,
    pub source_visible: Rc<Cell<bool>>,
    pub inner_visible: Rc<Cell<bool>>,
    pub inner: Option<Entity<ComponentDropTarget>>,
    pub inner_checks: Rc<Cell<usize>>,
    pub file_deliveries: Rc<Cell<usize>>,
    _subscriptions: Vec<Subscription>,
}

impl Fixture {
    pub fn new(cx: &mut TestAppContext, matching: bool) -> Self {
        Self::with_nesting(cx, matching, Nesting::None)
    }

    pub fn with_nesting(cx: &mut TestAppContext, matching: bool, nesting: Nesting) -> Self {
        let source_visible = Rc::new(Cell::new(true));
        let inner_visible = Rc::new(Cell::new(true));
        let inner_checks = Rc::new(Cell::new(0));
        let file_deliveries = Rc::new(Cell::new(0));
        let hover_allowed = Rc::new(Cell::new(true));
        let drop_allowed = Rc::new(Cell::new(true));
        let final_checks = Rc::new(Cell::new(0));
        let (source, target, board_target, inner, deliveries, subscriptions) = cx.update(|cx| {
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_ui::init(cx);

            let deliveries = Rc::new(RefCell::new(Vec::new()));
            let mut subscriptions = Vec::new();
            let mut inner = None;
            let mut file = None;
            let content = match nesting {
                Nesting::None | Nesting::FileOutside => None,
                Nesting::Component { matching, refuses } => {
                    let checks = inner_checks.clone();
                    let target =
                        ComponentDropTarget::new("column", "Column").with_drop_check(move |_| {
                            checks.set(checks.get() + 1);
                            if refuses { Err(REFUSAL) } else { Ok(()) }
                        });
                    let target = if matching {
                        target.accepts::<Card>()
                    } else {
                        target.accepts::<Attachment>()
                    };
                    let target = cx.new(|_| target);
                    let sink = deliveries.clone();
                    subscriptions.push(cx.subscribe(
                        &target,
                        move |_, event: &ComponentDropped, _| {
                            sink.borrow_mut()
                                .push((event.payload_id.clone(), event.target_id.clone()));
                        },
                    ));
                    inner = Some(target.clone());
                    Some(target.into())
                }
                Nesting::FileInside => {
                    let target = cx.new(|_| FileDropTarget::new("files", "Files"));
                    file = Some(target.clone());
                    Some(target.into())
                }
            };
            let mut target = ComponentDropTarget::new(TARGET_ID, TARGET_LABEL);
            if let Some(content) = content {
                target = target.with_content(
                    cx.new(|_| InnerSlot {
                        content,
                        visible: inner_visible.clone(),
                    })
                    .into(),
                );
            }
            let target = if matching {
                target.accepts::<Card>()
            } else {
                target.accepts::<Attachment>()
            };
            let hover = hover_allowed.clone();
            let allowed = drop_allowed.clone();
            let checks = final_checks.clone();
            let target = cx.new(|_| {
                target
                    .with_hover_check(move |_| hover.get())
                    .with_drop_check(move |_| {
                        checks.set(checks.get() + 1);
                        if allowed.get() { Ok(()) } else { Err(REFUSAL) }
                    })
            });
            let source = cx.new(|_| {
                ComponentDragSource::new(DragPayload::<Card>::new(ITEM_ID, KIND), |_, _, cx| {
                    cx.new(|_| Preview).into()
                })
                .with_move_targets([target.clone()])
            });
            let sink = deliveries.clone();
            subscriptions.push(
                cx.subscribe(&target, move |_, event: &ComponentDropped, _| {
                    sink.borrow_mut()
                        .push((event.payload_id.clone(), event.target_id.clone()));
                }),
            );
            let mut board_target: AnyView = target.clone().into();
            if matches!(nesting, Nesting::FileOutside) {
                let content = cx.new(|_| InnerSlot {
                    content: board_target,
                    visible: inner_visible.clone(),
                });
                let outer =
                    cx.new(|_| FileDropTarget::new("files", "Files").with_content(content.into()));
                board_target = outer.clone().into();
                file = Some(outer);
            }
            if let Some(file) = file {
                let count = file_deliveries.clone();
                subscriptions.push(cx.subscribe(&file, move |_, _: &FilesDropped, _| {
                    count.set(count.get() + 1);
                }));
            }
            (
                source,
                target,
                board_target,
                inner,
                deliveries,
                subscriptions,
            )
        });
        let window = cx.open_window(size(px(460.), px(280.)), |_, cx| Board {
            source,
            source_visible: source_visible.clone(),
            target: board_target,
            destination_focus: cx.focus_handle().tab_stop(true),
        });
        let mut fixture = Self {
            visual: VisualTestContext::from_window(window.into(), cx),
            target,
            deliveries,
            hover_allowed,
            drop_allowed,
            final_checks,
            source_visible,
            inner_visible,
            inner,
            inner_checks,
            file_deliveries,
            _subscriptions: subscriptions,
        };
        fixture.draw();
        fixture
    }

    pub fn source_snapshot(&mut self) -> TreeUpdate {
        self.visual.update(|window, cx| {
            let board = window.root::<Board>().unwrap().unwrap();
            board
                .read(cx)
                .source
                .read(cx)
                .debug_a11y_snapshot(window, cx)
        })
    }

    pub fn focus_in_destination(&mut self) -> bool {
        self.visual.update(|window, cx| {
            window
                .root::<Board>()
                .unwrap()
                .unwrap()
                .read(cx)
                .destination_focus
                .contains_focused(window, cx)
        })
    }

    pub fn draw(&mut self) {
        self.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.visual.run_until_parked();
    }

    pub fn start(&mut self) {
        let start = self
            .visual
            .debug_bounds("component-drag-source")
            .expect("draggable source surface")
            .center();
        self.visual
            .simulate_mouse_move(start, None, Default::default());
        self.visual
            .simulate_mouse_down(start, MouseButton::Left, Default::default());
        self.move_drag(start + point(px(8.), px(0.)));
    }

    pub fn target_point(&mut self) -> Point<Pixels> {
        self.visual
            .debug_bounds("target-region")
            .expect("drop target bounds")
            .center()
    }

    pub fn move_drag(&mut self, position: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(position, Some(MouseButton::Left), Default::default());
        self.draw();
    }

    pub fn release(&mut self, position: Point<Pixels>) {
        self.visual
            .simulate_mouse_up(position, MouseButton::Left, Default::default());
        self.draw();
    }
}

pub fn outside_target() -> Point<Pixels> {
    point(px(350.), px(220.))
}
