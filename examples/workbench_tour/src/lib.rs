use gpui::{
    App, AppContext, Context, IntoElement, ParentElement, Render, SharedString, Styled, Window, div,
};
use yard_shell::{Extension, Titled};
use yard_ui::{Label, List, ListItem, TextInput};

pub fn init(cx: &mut App, ext: &Extension) {
    if std::env::var("WORKBENCH_TOUR").as_deref() != Ok("on") {
        return;
    }
    let _group = tracing::info_span!("workbench-tour-init").entered();
    ext.register(cx, "workbench_tour.files", &[], |_, _, _, cx| {
        cx.new(|_| Files).into()
    });
    ext.register_title::<Files>(cx, "workbench_tour.files");
    ext.register(cx, "workbench_tour.note", &[], |node, _, _, cx| {
        let (title, text) = match node.as_str() {
            "workbench-tour-outline" => ("Outline", "Document outline"),
            "workbench-tour-output" => ("Output", "Build output"),
            _ => ("Problems", "No problems detected"),
        };
        cx.new(|_| Note { title, text }).into()
    });
    ext.register_title::<Note>(cx, "workbench_tour.note");
    ext.register(cx, "workbench_tour.editor", &[], |_, _, window, cx| {
        cx.new(|cx| TextInput::new(window, cx).placeholder("Type in the editor"))
            .into()
    });
    for (id, component, part) in [
        (
            "workbench-tour-files",
            "workbench_tour.files",
            "yard-primary-side-bar",
        ),
        (
            "workbench-tour-outline",
            "workbench_tour.note",
            "yard-secondary-side-bar",
        ),
        ("workbench-tour-output", "workbench_tour.note", "yard-panel"),
        (
            "workbench-tour-problems",
            "workbench_tour.note",
            "yard-panel",
        ),
    ] {
        ext.place(cx, id, component, part, "children");
        tracing::debug!(node = id, part, "placed tour content");
    }
    ext.place_root(cx, "workbench-tour-editor", "workbench_tour.editor");
}

struct Files;

impl Render for Files {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering workbench tour files");
        List::new().id("workbench-tour-files").children(
            ["Cargo.toml", "src/main.rs", "src/startup.rs"]
                .into_iter()
                .map(|name| ListItem::new(name).child(Label::new(name))),
        )
    }
}

impl Titled for Files {
    fn title(&self, _: &App) -> SharedString {
        "Files".into()
    }
}

struct Note {
    title: &'static str,
    text: &'static str,
}

impl Titled for Note {
    fn title(&self, _: &App) -> SharedString {
        self.title.into()
    }
}

impl Render for Note {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering workbench tour note");
        div().p_2().child(Label::new(self.text))
    }
}
