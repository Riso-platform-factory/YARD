#![cfg(feature = "dev")]
#![allow(dead_code)]

use gpui::{
    AnyElement, App, AppContext, Bounds, Entity, Pixels, TestAppContext, VisualTestContext, Window,
    px, size,
};
use yard_ui::{Column, DataTable, SelectionMode, Space, TableColumn};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Pending,
    Ready,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: u64,
    pub name: String,
    pub count: u32,
    pub status: Status,
}

pub fn rows(count: usize) -> Vec<Row> {
    (0..count)
        .map(|index| Row {
            id: 10_000 + index as u64,
            name: format!("Record {index}"),
            count: index as u32,
            status: if index % 2 == 0 {
                Status::Ready
            } else {
                Status::Pending
            },
        })
        .collect()
}

pub fn columns() -> Vec<TableColumn<Row>> {
    vec![
        Column::new("name", "Name", |row: &Row| &row.name)
            .formatter(|name| name.clone().into())
            .comparator(String::cmp)
            .width(Space::S48, 4., 2.)
            .erase(),
        Column::new("count", "Count", |row: &Row| &row.count)
            .formatter(|count| count.to_string().into())
            .comparator(u32::cmp)
            .width(Space::S48, 4., 2.)
            .resizable(false)
            .erase(),
        status_column().erase(),
    ]
}

pub fn status_column() -> Column<Row, Status> {
    Column::new("status", "Status", |row: &Row| &row.status)
        .formatter(|status| match status {
            Status::Pending => "Pending".into(),
            Status::Ready => "Ready".into(),
        })
        .comparator(Status::cmp)
        .width(Space::S48, 4., 2.)
}

pub fn create(
    id: &'static str,
    rows: Vec<Row>,
    columns: Vec<TableColumn<Row>>,
    selection: SelectionMode,
    cx: &mut App,
) -> Entity<DataTable<Row, u64>> {
    cx.new(|cx| DataTable::new(id, "Records", rows, |row| row.id, columns, selection, cx).unwrap())
}

pub fn open(
    app: &mut TestAppContext,
    width: f32,
    height: f32,
    content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
) -> VisualTestContext {
    struct Page<F>(F);

    impl<F: Fn(&mut Window, &mut App) -> AnyElement + 'static> gpui::Render for Page<F> {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            (self.0)(window, cx)
        }
    }

    let window = app.open_window(size(px(width), px(height)), |_, _| Page(content));
    VisualTestContext::from_window(window.into(), app)
}

pub fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

pub fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
}

pub fn drag(visual: &mut VisualTestContext, selector: &'static str, distance: f32) {
    use gpui::{MouseButton, point};

    let start = bounds(visual, selector).center();
    let end = start + point(px(distance), px(0.));
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    draw(visual);
}

pub fn reset(visual: &mut VisualTestContext, selector: &'static str) {
    use gpui::{MouseButton, MouseDownEvent, MouseUpEvent};
    let position = bounds(visual, selector).center();
    visual.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    visual.simulate_event(MouseUpEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    draw(visual);
}

pub fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = gpui::Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
    draw(visual);
}

pub fn click(visual: &mut VisualTestContext, selector: &'static str, modifiers: gpui::Modifiers) {
    let position = bounds(visual, selector).center();
    visual.simulate_mouse_move(position, None, modifiers);
    visual.simulate_mouse_down(position, gpui::MouseButton::Left, modifiers);
    visual.simulate_mouse_up(position, gpui::MouseButton::Left, modifiers);
    draw(visual);
}

pub fn open_with_menu(
    app: &mut TestAppContext,
    table: Entity<DataTable<Row, u64>>,
    width: f32,
    height: f32,
) -> VisualTestContext {
    use gpui::{InteractiveElement, IntoElement, ParentElement, Styled, div};

    let root = app.update(|cx| cx.focus_handle());
    open(app, width, height, move |window, cx| {
        div()
            .size_full()
            .relative()
            .track_focus(&root)
            .child(table.clone())
            .child(yard_ui::render_menu_overlay(&root, window, cx))
            .into_any_element()
    })
}

pub fn right_click(visual: &mut VisualTestContext, selector: &'static str) {
    let position = bounds(visual, selector).center();
    visual.simulate_mouse_move(position, None, Default::default());
    visual.simulate_mouse_down(position, gpui::MouseButton::Right, Default::default());
    visual.simulate_mouse_up(position, gpui::MouseButton::Right, Default::default());
    draw(visual);
}

pub const COPY_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-c"
} else {
    "ctrl-c"
};
