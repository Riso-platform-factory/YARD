use gpui::{App, AppContext, Context, IntoElement, ParentElement, Render, Styled, Window, div};
use std::time::Duration;
use yard_shell::{Extension, SideBar, View};
use yard_ui::{IconName, Label};

const GROUPS: [(&str, &str, &str, &str); 6] = [
    ("tour-title-left", "title_bar", "left", "Title Bar · Left"),
    (
        "tour-title-center",
        "title_bar",
        "center",
        "Title Bar · Middle",
    ),
    (
        "tour-title-right",
        "title_bar",
        "right",
        "Title Bar · Right",
    ),
    (
        "tour-status-left",
        "status_bar",
        "left",
        "Status Bar · Left",
    ),
    (
        "tour-status-center",
        "status_bar",
        "center",
        "Status Bar · Middle",
    ),
    (
        "tour-status-right",
        "status_bar",
        "right",
        "Status Bar · Right",
    ),
];

pub fn init(cx: &mut App, ext: &Extension) {
    if !matches!(
        std::env::var("WINDOW_BARS_TOUR").as_deref(),
        Ok("plain" | "joined")
    ) {
        return;
    }
    let _group = tracing::info_span!("window-bars-tour-register").entered();
    for (side, id, title, icon) in [
        (SideBar::Right, "explorer", "Explorer", IconName::Check),
        (SideBar::Right, "outline", "Outline", IconName::Info),
        (SideBar::Left, "tasks", "Tasks", IconName::Check),
        (SideBar::Left, "search", "Search", IconName::Info),
    ] {
        ext.register_view(
            cx,
            View::new(id).at(side).title(title).icon(icon.into()),
            move |_, cx| {
                cx.new(|_| TourLabel {
                    title,
                    seconds: None,
                })
                .into()
            },
        );
    }
    ext.set_view_badge(cx, "tasks", Some(3));
    let component = "window_bars_tour.label";
    ext.register(cx, component, &[], |node, _, _, cx| {
        let (_, _, _, title) = GROUPS
            .iter()
            .find(|(id, _, _, _)| *id == node.as_str())
            .expect("the tour places only known labels");
        cx.new(|cx| {
            let ticks = node.as_str() == "tour-status-right";
            if ticks {
                cx.spawn(async |view, cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_secs(1)).await;
                        if view
                            .update(cx, |view: &mut TourLabel, cx| {
                                let seconds = view.seconds.unwrap_or_default() + 1;
                                let _group =
                                    tracing::debug_span!("window-bars-tour-update", seconds)
                                        .entered();
                                view.seconds = Some(seconds);
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
            TourLabel {
                title,
                seconds: ticks.then_some(0),
            }
        })
        .into()
    });
    for (id, bar, slot, _) in GROUPS {
        ext.place(cx, id, component, bar, slot);
    }
}

struct TourLabel {
    title: &'static str,
    seconds: Option<u64>,
}

impl Render for TourLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = self.seconds.map_or_else(
            || self.title.to_owned(),
            |seconds| format!("{} · {seconds}s", self.title),
        );
        div()
            .px_1()
            .border_1()
            .border_color(yard_ui::palette(cx).border)
            .child(Label::new(label))
    }
}
