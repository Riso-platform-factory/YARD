use gpui::{
    AnyView, AppContext, Context, Entity, ExternalPaths, FileDropEvent, IntoElement, Pixels, Point,
    Render, Styled, Subscription, TestAppContext, VisualTestContext, Window, div, px, size,
};
use std::{cell::RefCell, path::PathBuf, rc::Rc};
use yard_ui::drag_drop::{FileDropTarget, FilesDropped};

pub const LABEL: &str = "Import artwork";
#[allow(
    dead_code,
    reason = "only the drop and chooser suites assert suffix refusals"
)]
pub const SUFFIX_REASON: &str = "File type not accepted";
pub const CHOOSE: &str = "artwork/choose-files";

pub struct Target {
    pub entity: Entity<FileDropTarget>,
    pub batches: Rc<RefCell<Vec<Vec<PathBuf>>>>,
    _subscription: Subscription,
}

impl Target {
    pub fn new(cx: &mut TestAppContext, target: FileDropTarget) -> Self {
        cx.update(|cx| {
            let entity = cx.new(|_| target);
            let batches = Rc::new(RefCell::new(Vec::new()));
            let sink = batches.clone();
            let subscription = cx.subscribe(&entity, move |_, event: &FilesDropped, _| {
                sink.borrow_mut().push(event.paths.clone());
            });
            Self {
                entity,
                batches,
                _subscription: subscription,
            }
        })
    }

    pub fn show(&self, cx: &mut TestAppContext) -> VisualTestContext {
        let target = self.entity.clone().into();
        let window = cx.open_window(size(px(460.), px(280.)), |_, _| Host(Some(target)));
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        draw(&mut visual);
        visual
    }
}

pub fn status_text(target: &Target, visual: &mut VisualTestContext) -> String {
    visual
        .update(|window, cx| target.entity.read(cx).debug_a11y_snapshot(window, cx))
        .nodes
        .iter()
        .find_map(|(_, node)| {
            (node.role() == gpui::Role::Status).then(|| node.label().unwrap().to_owned())
        })
        .expect("accessible result")
}

pub struct Host(pub Option<AnyView>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use gpui::ParentElement as _;
        div().size_full().children(self.0.iter().cloned())
    }
}

pub fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

pub fn drop_point(visual: &mut VisualTestContext, selector: &'static str) -> Point<Pixels> {
    visual
        .debug_bounds(selector)
        .expect("target chooser")
        .center()
}

pub fn enter(visual: &mut VisualTestContext, paths: &[PathBuf]) {
    let position = drop_point(visual, CHOOSE);
    visual.simulate_event(FileDropEvent::Entered {
        position,
        paths: ExternalPaths(paths.iter().cloned().collect()),
    });
    draw(visual);
}

pub fn submit(visual: &mut VisualTestContext) {
    let position = drop_point(visual, CHOOSE);
    visual.simulate_event(FileDropEvent::Submit { position });
    draw(visual);
}

pub fn init(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
    });
}
