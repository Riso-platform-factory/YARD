//! Shared fixtures and helpers for `c5-tab-focus` contract tests.
#![allow(dead_code)]

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, Modifiers, ParentElement,
    Pixels, Quad, Render, Role, SharedString, StatefulInteractiveElement, Styled, TestAppContext,
    VisualTestContext, WeakEntity, Window, WindowHandle, WindowId, WindowOptions, div, px, size,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};
use yard_shell::{self as shell, Emptiable, Extension, ItemTabs, Items, Shell, Titled};
use yard_ui::{TextInput, v_flex};

/// Card with real `yard_ui::TextInput` fields, optional title, emptiness, and hideable fields.
pub struct FieldsCard {
    pub node: String,
    pub title: SharedString,
    pub fields: Vec<Entity<TextInput>>,
    pub hidden_indices: BTreeSet<usize>,
    pub empty: bool,
}

impl FieldsCard {
    pub fn new(
        node: String,
        title: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fields = (0..2)
            .map(|i| cx.new(|cx| TextInput::new(window, cx).label(format!("{node} field {i}"))))
            .collect();
        Self {
            node,
            title,
            fields,
            hidden_indices: BTreeSet::new(),
            empty: false,
        }
    }

    pub fn field(&self, index: usize) -> Entity<TextInput> {
        self.fields[index].clone()
    }

    pub fn hide_field(&mut self, index: usize, cx: &mut Context<Self>) {
        self.hidden_indices.insert(index);
        cx.notify();
    }

    pub fn replace_field(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let node = self.node.clone();
        self.fields[index] =
            cx.new(|cx| TextInput::new(window, cx).label(format!("{node} replacement {index}")));
        cx.notify();
    }

    pub fn set_empty(&mut self, empty: bool, cx: &mut Context<Self>) {
        self.empty = empty;
        cx.notify();
    }
}

impl Titled for FieldsCard {
    fn title(&self, _: &App) -> SharedString {
        self.title.clone()
    }
}

impl Emptiable for FieldsCard {
    fn is_empty(&self, _: &App) -> bool {
        self.empty
    }
}

impl Render for FieldsCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        v_flex()
            .debug_selector(move || format!("CARD-{node}"))
            .size_full()
            .p_4()
            .gap_2()
            .children(self.fields.iter().enumerate().filter_map(|(i, input)| {
                if self.hidden_indices.contains(&i) {
                    return None;
                }
                let node = self.node.clone();
                Some(
                    div()
                        .w(px(240.))
                        .debug_selector(move || format!("FIELD-{node}-{i}"))
                        .child(input.clone()),
                )
            }))
    }
}

/// Card with no focusable control inside.
pub struct PlainCard {
    pub node: String,
    pub title: SharedString,
}

impl Titled for PlainCard {
    fn title(&self, _: &App) -> SharedString {
        self.title.clone()
    }
}

impl Render for PlainCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .debug_selector(move || format!("CARD-{node}"))
            .size_full()
    }
}

/// Item-tabs model whose `new_item` can notify immediately or wait for `apply`.
pub struct Names {
    pub names: Vec<SharedString>,
    pub later: bool,
    pub added: usize,
    pub to_add: Vec<SharedString>,
    pub asked_close: Vec<SharedString>,
}

impl Names {
    pub fn new(names: &[&str]) -> Self {
        Self {
            names: names.iter().map(|s| SharedString::from(*s)).collect(),
            later: false,
            added: 0,
            to_add: Vec::new(),
            asked_close: Vec::new(),
        }
    }

    pub fn apply(&mut self, cx: &mut Context<Self>) {
        let asked = std::mem::take(&mut self.asked_close);
        self.names.retain(|n| !asked.contains(n));
        self.names.append(&mut self.to_add);
        cx.notify();
    }
}

impl Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.names.clone()
    }
}

impl ItemTabs for Names {
    fn close_item(&mut self, key: &SharedString, _: &mut Window, cx: &mut Context<Self>) {
        if self.later {
            self.asked_close.push(key.clone());
            return;
        }
        self.names.retain(|n| n != key);
        cx.notify();
    }

    fn new_item(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.added += 1;
        let key = SharedString::from(format!("new-{}", self.added));
        if self.later {
            self.to_add.push(key);
            return;
        }
        self.names.push(key);
        cx.notify();
    }
}

/// Side bar view with a real `TextInput`.
pub struct InputSideView {
    pub input: Entity<TextInput>,
}

impl InputSideView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(window, cx).label("Side bar field"));
        Self { input }
    }
}

impl Render for InputSideView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().p_2().child(
            div()
                .w(px(200.))
                .debug_selector(|| "SIDE-FIELD".to_string())
                .child(self.input.clone()),
        )
    }
}

/// Page view with a real `TextInput`.
pub struct InputPageView {
    pub input: Entity<TextInput>,
}

impl InputPageView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(window, cx).label("Page field"));
        Self { input }
    }
}

impl Render for InputPageView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().p_4().child(
            div()
                .w(px(240.))
                .debug_selector(|| "PAGE-FIELD".to_string())
                .child(self.input.clone()),
        )
    }
}

/// Modal view containing a real `TextInput`.
pub struct InputModal {
    pub focus: FocusHandle,
    pub input: Entity<TextInput>,
}

impl InputModal {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let input = cx.new(|cx| TextInput::new(window, cx).label("Modal field"));
        Self { focus, input }
    }
}

impl Focusable for InputModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for InputModal {}

impl yard_ui::ModalView for InputModal {}

impl Render for InputModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("input-modal")
            .role(Role::Dialog)
            .aria_label("Input modal")
            .debug_selector(|| "MODAL-INPUT".to_string())
            .track_focus(&self.focus)
            .w(px(300.))
            .h(px(120.))
            .p_4()
            .child(
                div()
                    .w(px(240.))
                    .debug_selector(|| "MODAL-FIELD".to_string())
                    .child(self.input.clone()),
            )
    }
}

type CardMap = BTreeMap<(WindowId, String), WeakEntity<FieldsCard>>;

/// Per-window registry of created `FieldsCard` entities.
#[derive(Clone, Default)]
pub struct Cards(Rc<RefCell<CardMap>>);

impl Cards {
    pub fn insert(&self, window: WindowId, node: String, entity: &Entity<FieldsCard>) {
        self.0
            .borrow_mut()
            .insert((window, node), entity.downgrade());
    }

    pub fn get(&self, window: WindowHandle<Shell>, node: &str) -> Entity<FieldsCard> {
        let id = window.window_id();
        self.0
            .borrow()
            .get(&(id, node.to_string()))
            .and_then(WeakEntity::upgrade)
            .unwrap_or_else(|| panic!("missing FieldsCard for {node} in {id:?}"))
    }

    pub fn field(
        &self,
        window: WindowHandle<Shell>,
        node: &str,
        index: usize,
        cx: &TestAppContext,
    ) -> Entity<TextInput> {
        let card = self.get(window, node);
        cx.read(|cx| card.read(cx).field(index))
    }

    pub fn text(
        &self,
        window: WindowHandle<Shell>,
        node: &str,
        index: usize,
        cx: &TestAppContext,
    ) -> String {
        let input = self.field(window, node, index, cx);
        cx.read(|cx| input.read(cx).text().to_owned())
    }
}

pub fn init_shell(cx: &mut App) {
    yard_ui::init(cx);
    shell::bind_default_keys(cx);
    yard_ui::bind_text_input_keys(cx);
}

pub fn register_components(cx: &mut App, ext: &Extension, cards: &Cards) {
    let created = cards.clone();
    ext.register(cx, "tour.fields", &[], move |node, _, window, cx| {
        let node_name = node.to_string();
        let title = SharedString::from(node_name.clone());
        let entity = cx.new(|cx| FieldsCard::new(node_name.clone(), title, window, cx));
        created.insert(window.window_handle().window_id(), node_name, &entity);
        entity.into()
    });
    ext.register_title::<FieldsCard>(cx, "tour.fields");
    ext.register_empty::<FieldsCard>(cx, "tour.fields");

    ext.register(cx, "tour.plain", &[], |node, _, _, cx| {
        let node_name = node.to_string();
        let title = SharedString::from(node_name.clone());
        cx.new(|_| PlainCard {
            node: node_name,
            title,
        })
        .into()
    });
    ext.register_title::<PlainCard>(cx, "tour.plain");
}

pub fn register_fields_with_titles(
    cx: &mut App,
    ext: &Extension,
    cards: &Cards,
    titles: BTreeMap<String, SharedString>,
) {
    let created = cards.clone();
    ext.register(cx, "tour.fields", &[], move |node, _, window, cx| {
        let node_name = node.to_string();
        let title = titles
            .get(&node_name)
            .cloned()
            .unwrap_or_else(|| SharedString::from(node_name.clone()));
        let entity = cx.new(|cx| FieldsCard::new(node_name.clone(), title, window, cx));
        created.insert(window.window_handle().window_id(), node_name, &entity);
        entity.into()
    });
    ext.register_title::<FieldsCard>(cx, "tour.fields");
    ext.register_empty::<FieldsCard>(cx, "tour.fields");
}

pub fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    cx.run_until_parked();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

pub fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let open = cx.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    cx.simulate_window_resize(window.into(), size(px(1000.), px(700.)));
    draw(window, cx);
    window
}

pub fn activate(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

pub fn selector(name: impl Into<String>) -> &'static str {
    Box::leak(name.into().into_boxed_str())
}

pub fn click(
    visual: &mut VisualTestContext,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    sel: &str,
) {
    let sel = selector(sel);
    let at = visual
        .debug_bounds(sel)
        .unwrap_or_else(|| panic!("missing {sel}"))
        .center();
    visual.simulate_click(at, Modifiers::default());
    draw(window, cx);
}

pub fn click_no_draw(visual: &mut VisualTestContext, sel: &str) {
    let sel = selector(sel);
    let at = visual
        .debug_bounds(sel)
        .unwrap_or_else(|| panic!("missing {sel}"))
        .center();
    visual.simulate_click(at, Modifiers::default());
}

pub fn click_close_tab(
    visual: &mut VisualTestContext,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    node: &str,
) {
    let tab_sel = selector(format!("TAB-{node}"));
    let tab = visual
        .debug_bounds(tab_sel)
        .unwrap_or_else(|| panic!("missing {tab_sel}"))
        .center();
    visual.simulate_mouse_move(tab, None, Modifiers::default());
    draw(window, cx);
    let close_sel = selector(format!("CLOSE-{node}"));
    let close = visual
        .debug_bounds(close_sel)
        .unwrap_or_else(|| panic!("missing {close_sel}"))
        .center();
    visual.simulate_click(close, Modifiers::default());
    draw(window, cx);
}

pub fn type_text(
    visual: &mut VisualTestContext,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    text: &str,
) {
    visual.simulate_input(text);
    draw(window, cx);
}

pub fn selected(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    tabs: &str,
) -> Option<String> {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            shell::selected_tab(window, cx, tabs).map(|id| id.to_string())
        })
        .unwrap()
}

pub fn focused_node_id(visual: &mut VisualTestContext) -> Option<String> {
    visual.update(|window, cx| shell::focused_node(window, cx).map(|id| id.to_string()))
}

pub fn focus_container(window: WindowHandle<Shell>, cx: &mut TestAppContext, tabs: &str) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            let handle = shell::node_focus_handle(window, cx, tabs)
                .unwrap_or_else(|| panic!("missing focus handle for {tabs}"));
            handle.focus(window, cx);
        })
        .unwrap();
}

pub fn focus_input(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    input: &Entity<TextInput>,
) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            let handle = input.focus_handle(cx);
            handle.focus(window, cx);
        })
        .unwrap();
}

pub fn input_text(cx: &TestAppContext, input: &Entity<TextInput>) -> String {
    cx.read(|cx| input.read(cx).text().to_owned())
}

pub fn is_focused(visual: &mut VisualTestContext, handle: &FocusHandle) -> bool {
    visual.update(|window, _| handle.is_focused(window))
}

fn has_border(quad: &Quad) -> bool {
    quad.border_widths.top.as_f32() > 0.
        || quad.border_widths.right.as_f32() > 0.
        || quad.border_widths.bottom.as_f32() > 0.
        || quad.border_widths.left.as_f32() > 0.
}

fn has_focus_ring_in(
    quads: &[Quad],
    bounds: Bounds<Pixels>,
    scale_factor: f32,
    border_focused: Hsla,
) -> bool {
    const TOLERANCE: f32 = 4.0;
    quads.iter().any(|quad| {
        if quad.border_color != border_focused || !has_border(quad) {
            return false;
        }
        let in_pixels = quad.bounds.map(|edge| px(edge.as_f32() / scale_factor));
        f32::from(in_pixels.left()) >= f32::from(bounds.left()) - TOLERANCE
            && f32::from(in_pixels.top()) >= f32::from(bounds.top()) - TOLERANCE
            && f32::from(in_pixels.right()) <= f32::from(bounds.right()) + TOLERANCE
            && f32::from(in_pixels.bottom()) <= f32::from(bounds.bottom()) + TOLERANCE
    })
}

pub fn ring_visible_on(visual: &mut VisualTestContext, sel: &str) -> bool {
    let sel = selector(sel);
    let bounds = visual
        .debug_bounds(sel)
        .unwrap_or_else(|| panic!("{sel} has bounds"));
    let (quads, scale, border_focused) = visual.update(|window, cx| {
        (
            window.painted_quads(),
            window.scale_factor(),
            yard_ui::palette(cx).border_focused,
        )
    });
    has_focus_ring_in(&quads, bounds, scale, border_focused)
}
