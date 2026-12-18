//! Shared page lifecycle for the development tours.
use gpui::{
    AnyView, App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render,
    Styled, Window, div,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use yard_shell::{Extension, Page, PageClose};
use yard_ui::{Card, Label, Space, Tab, TabBar, v_flex};

type Builder = Rc<dyn Fn(&str, &mut Window, &mut App) -> Option<Content>>;
type Callback = Rc<dyn Fn(&mut App)>;
type Resume = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct Content {
    view: AnyView,
    stop: Option<Callback>,
    resume: Option<Resume>,
    on_case: Option<Callback>,
}

impl Content {
    #[allow(dead_code)]
    fn new(view: AnyView) -> Self {
        Self {
            view,
            stop: None,
            resume: None,
            on_case: None,
        }
    }
    #[allow(dead_code)]
    pub fn kept(
        view: AnyView,
        stop: impl Fn(&mut App) + 'static,
        resume: impl Fn(&mut App) + 'static,
    ) -> Self {
        Self {
            view,
            stop: Some(Rc::new(stop)),
            resume: Some(Rc::new(move |_, cx| resume(cx))),
            on_case: None,
        }
    }
    #[allow(dead_code)]
    pub fn on_resume(mut self, resume: impl Fn(&mut App) + 'static) -> Self {
        self.resume = Some(Rc::new(move |_, cx| resume(cx)));
        self
    }
    #[allow(dead_code)]
    pub fn holding<T: 'static>(
        view: AnyView,
        entity: gpui::Entity<T>,
        stop: impl Fn(&mut T, &mut Context<T>) + 'static,
        resume: impl Fn(&mut T, &mut Context<T>) + 'static,
    ) -> Self {
        let closing = entity.downgrade();
        let opening = closing.clone();
        Self::kept(
            view,
            move |cx| {
                let _ = closing.update(cx, |this, cx| stop(this, cx));
            },
            move |cx| {
                let _ = opening.update(cx, |this, cx| resume(this, cx));
            },
        )
    }

    #[allow(dead_code)]
    pub fn holding_window<T: 'static>(
        view: AnyView,
        entity: gpui::Entity<T>,
        stop: impl Fn(&mut T, &mut Context<T>) + 'static,
        resume: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Self {
        let opening = entity.downgrade();
        let mut content = Self::holding(view, entity, stop, |_, _| {});
        content.resume = Some(Rc::new(move |window, cx| {
            let _ = opening.update(cx, |this, cx| resume(this, window, cx));
        }));
        content
    }

    #[allow(dead_code)]
    pub fn case_action(
        view: AnyView,
        stop: impl Fn(&mut App) + 'static,
        on_case: impl Fn(&mut App) + 'static,
    ) -> Self {
        Self {
            view,
            stop: Some(Rc::new(stop)),
            resume: None,
            on_case: Some(Rc::new(on_case)),
        }
    }
}

struct TourPage {
    name: &'static str,
    cases: &'static [&'static str],
    case: String,
    content: Option<Content>,
    active: bool,
    build: Builder,
}

#[allow(dead_code)]
pub fn register(
    cx: &mut App,
    extension: &Extension,
    name: &'static str,
    title: &'static str,
    variable: &'static str,
    cases: &'static [&'static str],
    build: impl Fn(&str, &mut Window, &mut App) -> Option<AnyView> + 'static,
) {
    register_with(
        cx,
        extension,
        name,
        title,
        variable,
        cases,
        move |case, window, cx| build(case, window, cx).map(Content::new),
    );
}

#[allow(dead_code)]
pub fn register_with(
    cx: &mut App,
    extension: &Extension,
    name: &'static str,
    title: &'static str,
    variable: &'static str,
    cases: &'static [&'static str],
    build: impl Fn(&str, &mut Window, &mut App) -> Option<Content> + 'static,
) {
    let pages = Rc::new(RefCell::new(BTreeMap::<
        gpui::WindowId,
        gpui::WeakEntity<TourPage>,
    >::new()));
    let closing = pages.clone();
    let quitting = pages.clone();
    cx.on_app_quit(move |cx| {
        let pages: Vec<_> = quitting.borrow().values().cloned().collect();
        for page in pages {
            let _ = page.update(cx, |page, cx| page.stop("quit", cx));
        }
        async {}
    })
    .detach();
    let build: Builder = Rc::new(build);
    let case = std::env::var(variable).unwrap_or_else(|_| cases[0].to_owned());
    extension.register_page(
        cx,
        Page::new(format!("tour:{name}"))
            .title(title)
            .restore_span(move || tracing::info_span!("tour-open", tour = name, via = "restore"))
            .on_close(move |reason, window, cx| {
                let page = closing
                    .borrow()
                    .get(&window.window_handle().window_id())
                    .cloned();
                if let Some(page) = page {
                    let _ = page.update(cx, |page, cx| {
                        page.stop(
                            if reason == PageClose::Quit {
                                "quit"
                            } else {
                                "close"
                            },
                            cx,
                        );
                        cx.notify();
                    });
                }
            }),
        move |window, cx| {
            let content = build(&case, window, cx);
            let page = cx.new(|_| TourPage {
                name,
                cases,
                case: case.clone(),
                content,
                active: true,
                build: build.clone(),
            });
            pages
                .borrow_mut()
                .insert(window.window_handle().window_id(), page.downgrade());
            page.into()
        },
    );
}

impl TourPage {
    fn stop(&mut self, reason: &str, cx: &mut App) {
        if self.active {
            let _group = tracing::debug_span!("tour-stop", tour = self.name, reason).entered();
            if let Some(content) = &self.content
                && let Some(stop) = &content.stop
            {
                stop(cx);
            }
            self.active = false;
            tracing::debug!("stopped page holdings");
        }
    }
}

impl Render for TourPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.active {
            if let Some(content) = &self.content {
                if let Some(resume) = &content.resume {
                    resume(window, cx);
                }
            } else {
                self.content = (self.build)(&self.case, window, cx);
            }
            self.active = true;
        }
        let page = cx.weak_entity();
        let tabs = (self.cases.len() > 1).then(|| {
            let selector = format!("tour-cases:{}", self.name);
            div()
                .flex_none()
                .h(yard_ui::tab_bar_height(cx))
                .debug_selector(move || selector)
                .child(
                    TabBar::new("tour-cases")
                        .aria_label(
                            yard_i18n::try_t(cx, "tour_list.cases")
                                .unwrap_or_else(|| "Cases".into()),
                        )
                        .tabs(
                            self.cases
                                .iter()
                                .map(|case| {
                                    let case = *case;
                                    let page = page.clone();
                                    Tab::new(case, case).selected(self.case == case).on_click(
                                        move |window, cx| {
                                            let _ = page.update(cx, |page, cx| {
                                                page.stop("case", cx);
                                                page.content.take();
                                                page.case = case.to_owned();
                                                let _group = tracing::info_span!(
                                                    "tour-case",
                                                    tour = page.name,
                                                    case
                                                )
                                                .entered();
                                                page.content = (page.build)(case, window, cx);
                                                if let Some(content) = &page.content
                                                    && let Some(action) = &content.on_case
                                                {
                                                    action(cx);
                                                }
                                                page.active = true;
                                                cx.notify();
                                            });
                                        },
                                    )
                                })
                                .collect(),
                        ),
                )
        });
        v_flex()
            .size_full()
            .gap(Space::S8.rems(cx))
            .children(tabs)
            .child(
                div()
                    .tab_group()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .children(self.content.as_ref().map(|content| content.view.clone()))
                    .children(self.content.is_none().then(|| {
                        Card::new().child(
                            Label::new("Unknown or refused tour case").id("tour-refused-case"),
                        )
                    })),
            )
    }
}
