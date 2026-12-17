//! S43 review regressions: focus, independent identities, resizing and modals.
#[path = "window_bars_support/pages.rs"]
mod pages;
#[path = "page_tabs_support/mod.rs"]
mod support;
mod window_bars_support;
use gpui::{
    App, AppContext, FocusHandle, Focusable, Role, TestAppContext, VisualTestContext, point, px,
};
use pages::*;
use support::*;
use window_bars_support::*;
use yard_shell::Extension;
use yard_test::press_key;

#[gpui::test]
fn leaving_via_a_side_bar_still_remembers_the_pages_last_control(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        focus_pages(cx, ext);
        register(cx, ext, "explorer", yard_app::SideBar::Left, "Explorer", 0);
    }
    let app = large_app(cx, both_open(), fixture);
    let window = app.window().into();
    let mut visual = app.visual(cx);
    open(window, cx, "two");
    open(window, cx, "one");
    let second = control(cx, "one", 1);
    visual.update(|window, cx| second.focus(window, cx));
    draw(window, cx);
    let side = cx.read(|cx| cx.global::<Views>().focus["explorer"].clone());
    visual.update(|window, cx| side.focus(window, cx));
    draw(window, cx);
    select(&mut visual, "two");
    draw(window, cx);
    assert!(visual.update(|window, _| side.is_focused(window)));
    let next = control(cx, "two", 0);
    visual.update(|window, cx| next.focus(window, cx));
    draw(window, cx);
    select(&mut visual, "one");
    draw(window, cx);
    assert_focused(&mut visual, cx, "one", 1);
}

#[gpui::test]
fn resizing_a_settled_strip_reveals_the_selected_last_tab(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        counted_root(cx, ext);
        for id in MANY {
            register_page(cx, ext, id, "Long document title");
        }
    }
    let (app, window) = app(cx, fixture);
    let mut visual = app.visual(cx);
    for id in MANY {
        open(window, cx, id);
    }
    let before = bounds(&mut visual, "page-tab:t29");
    assert_eq!(bounds(&mut visual, "page-tabs").intersect(&before), before);
    draw(window, cx);
    resize(window, cx, 700., 900.);
    draw(window, cx);
    let selected = bounds(&mut visual, "page-tab:t29");
    assert_eq!(
        bounds(&mut visual, "page-tabs").intersect(&selected),
        selected,
        "selected tab stays fully visible after the strip narrows without selection changing"
    );
    assert_eq!(open_ids(window, cx).last().map(String::as_str), Some("t29"));
}

type Nodes = Vec<(gpui::accesskit::NodeId, gpui::accesskit::Node)>;
fn nodes(visual: &mut VisualTestContext) -> Nodes {
    visual.update(yard_ui::debug_enable_production_a11y);
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let frames = visual.update(yard_ui::debug_take_production_a11y_updates);
    frames
        .last()
        .expect("production AccessKit frame")
        .nodes
        .clone()
}
fn click_named(visual: &mut VisualTestContext, role: Role, label: &str) {
    let nodes = nodes(visual);
    let matched: Vec<_> = nodes
        .iter()
        .filter(|(_, node)| node.role() == role && node.label() == Some(label))
        .collect();
    assert_eq!(matched.len(), 1, "one {role:?} named {label}");
    let rect = matched[0].1.bounds().expect("control bounds");
    let scale = visual.update(|window, _| window.scale_factor());
    visual.simulate_click(
        point(
            px((rect.x0 + rect.x1) as f32 / 2. / scale),
            px((rect.y0 + rect.y1) as f32 / 2. / scale),
        ),
        Default::default(),
    );
    visual.run_until_parked();
}

#[gpui::test]
fn root_and_a_page_with_the_same_string_id_have_independent_tabs(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        counted_root(cx, ext);
        register_page(cx, ext, "document", "Collision page");
    }
    let (app, window) = app(cx, fixture);
    let mut visual = app.visual(cx);
    let title = visual.window_title().expect("root title");
    click_named(&mut visual, Role::Tab, &title);
    draw(window, cx);
    bounds(&mut visual, "document");
    open(window, cx, "document");
    let tree = nodes(&mut visual);
    let tabs: Vec<_> = tree
        .iter()
        .filter(|(_, node)| node.role() == Role::Tab)
        .collect();
    assert_eq!(tabs.len(), 2, "root and registered page both have tabs");
    assert_ne!(
        tabs[0].0, tabs[1].0,
        "root and page must have distinct element-derived AccessKit ids"
    );
    assert_eq!(
        tabs.iter()
            .filter(|(_, node)| node.is_selected() == Some(true))
            .count(),
        1,
        "exactly one tab is selected"
    );
    click_named(&mut visual, Role::Tab, &title);
    draw(window, cx);
    absent(&mut visual, &["page-document"]);
    bounds(&mut visual, "document");
    click_named(&mut visual, Role::Tab, "Collision page");
    draw(window, cx);
    bounds(&mut visual, "page-document");
    click_named(&mut visual, Role::Button, "Close Collision page");
    draw(window, cx);
    assert!(
        open_ids(window, cx).is_empty(),
        "the colliding page closes normally"
    );
    close(window, cx, "document");
    dispatch(&mut visual, "yard::ClosePage");
    draw(window, cx);
    bounds(&mut visual, "document");
    assert_eq!(cx.windows(), [window]);
}

struct InputModal(gpui::Entity<yard_ui::TextInput>);
impl Focusable for InputModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.focus_handle(cx)
    }
}
impl gpui::EventEmitter<gpui::DismissEvent> for InputModal {}
impl yard_ui::ModalView for InputModal {}
impl gpui::Render for InputModal {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement, Styled};
        gpui::div().w(px(320.)).child(self.0.clone())
    }
}
fn modal_keeps_key(cx: &mut TestAppContext, key: &str) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    open(window, cx, "two");
    let input = visual.update(|window, cx| {
        let input = cx.new(|cx| yard_ui::TextInput::new(window, cx).label("Modal input"));
        let view = input.clone();
        ext(cx).toggle_modal(window, cx, |_, _| InputModal(view));
        input
    });
    draw(window, cx);
    let focus = cx.read(|cx| input.focus_handle(cx));
    {
        press_key(&mut visual, key);
        draw(window, cx);
        assert_eq!(
            shown(&mut visual),
            Some("two"),
            "{key} must not change pages under the modal"
        );
        assert_eq!(open_ids(window, cx), ["one", "two"]);
        assert!(visual.update(|window, cx| yard_shell::has_modal(window, cx)));
        assert!(visual.update(|window, _| focus.is_focused(window)));
    }
}

#[gpui::test]
fn modal_keeps_next_page_key(cx: &mut TestAppContext) {
    modal_keeps_key(cx, "ctrl-tab");
}
#[gpui::test]
fn modal_keeps_previous_page_key(cx: &mut TestAppContext) {
    modal_keeps_key(cx, "ctrl-shift-tab");
}
#[gpui::test]
fn modal_keeps_close_page_key(cx: &mut TestAppContext) {
    modal_keeps_key(cx, CLOSE_KEY);
}
