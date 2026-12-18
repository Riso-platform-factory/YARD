//! Exercises opt-in spelling in the application’s text editors.
#![cfg(feature = "dev")]

use gpui::{
    App, AppContext as _, Context, Div, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div,
};
use yard_shell::Extension;
use yard_ui::{
    Card, CardScroll, Headline, HeadlineSize, SectionHeader, Space, Spellcheck, SpellcheckStatus,
    SpellcheckUnavailable, StatusLine, Switch, TextArea, TextField, v_flex,
};

const VARIABLE: &str = "SPELLCHECK_TOUR";
const PREFIX: &str = "spellcheck-tour";
const SWITCH: &str = "spellcheck-tour-spelling-switch";
const TEXT_AREA: &str = "spellcheck-tour-text-area";
const MENU_EDITOR: &str = "spellcheck-tour-menu-editor";
const ENGLISH: &str = "en";
const VIETNAMESE: &str = "vi";

const AREA_SAMPLE: &str = "The libary opens early on Satuday.\n\
    Tôi đang đoc sách trong thư viẹn.\n\
    Please return the books before noon.\n\
    Chúng tôi sẽ gặp nhau ở cổng.\n\
    The librarrian can help you find a book.\n\
    Hôm nay trời đẹp và có gió nhẹ.";
const MENU_SAMPLE: &str = "Chek the adress before you recieve the parcel.";

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "spellcheck_tour",
        "Spellcheck",
        "SPELLCHECK_TOUR",
        &["fields", "menu"],
        move |_selected_case, _window, cx| {
            let _extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let fields = match value.to_str() {
                Some("fields") => true,
                Some("menu") => false,
                _ => {
                    log::warn!("Unknown {VARIABLE} case");
                    tracing::warn!("Unknown {VARIABLE} case");
                    return None;
                }
            };
            let _group = tracing::info_span!("spellcheck-tour-init").entered();
            let view: gpui::AnyView = {
                let tour = cx.new(|cx| {
                    if fields {
                        Tour::Fields(Fields::new(_window, cx))
                    } else {
                        Tour::Menu(new_field(
                            "Spelling menu",
                            MENU_SAMPLE,
                            ENGLISH,
                            _window,
                            cx,
                        ))
                    }
                });
                cx.new(|_| CardScroll::new(tour).with_title(|_| "Spellcheck".into()))
                    .into()
            };

            tracing::debug!("placed the tour card");
            Some(view)
        },
    );
}

enum Tour {
    Fields(Fields),
    Menu(Entity<TextField>),
}

struct Fields {
    spelling: bool,
    area: Entity<TextArea>,
    english: Entity<TextField>,
    vietnamese: Entity<TextField>,
    password: Entity<TextField>,
}

impl Fields {
    fn new(window: &mut Window, cx: &mut Context<Tour>) -> Self {
        let area = new_area("Mixed text", AREA_SAMPLE, 3, window, cx);
        let english = new_field("English", "A freind brought a book.", ENGLISH, window, cx);
        let vietnamese = new_field("Vietnamese", "Tôi thich đọc sách.", VIETNAMESE, window, cx);
        let password = cx.new(|cx| {
            let mut field = TextField::new(window, cx).masked(true);
            field
                .input()
                .update(cx, |input, cx| input.set_label("Password", cx));
            field.set_text("boook-passwrod", cx);
            field
        });
        Self {
            spelling: true,
            area,
            english,
            vietnamese,
            password,
        }
    }

    fn toggle(&mut self, enabled: bool, cx: &mut Context<Tour>) {
        self.spelling = enabled;
        self.area.update(cx, |area, cx| {
            area.set_spellcheck(spelling(enabled, ENGLISH), cx);
        });
        for (field, language) in [(&self.english, ENGLISH), (&self.vietnamese, VIETNAMESE)] {
            field.update(cx, |field, cx| {
                field.set_spellcheck(spelling(enabled, language), cx);
            });
        }
        cx.notify();
    }

    fn render(&self, card: Card, window: &Window, cx: &Context<Tour>) -> Card {
        let tour = cx.weak_entity();
        let switch = Switch::new(SWITCH, "Spelling", self.spelling)
            .show_label(true)
            .on_toggle(move |enabled, _, cx| {
                let _ = tour.update(cx, |tour, cx| {
                    if let Tour::Fields(fields) = tour {
                        fields.toggle(enabled, cx);
                    }
                });
            });
        let area = group(0, "Mixed text", cx)
            .child(CardScroll::focus_target(
                div()
                    .self_start()
                    .debug_selector(|| SWITCH.into())
                    .child(switch),
            ))
            .child(area_control(&self.area, TEXT_AREA, window, cx))
            .child(status(
                0,
                Some(("text-area", "Mixed text")),
                self.area.read(cx).spellcheck_status(cx),
            ));
        card.child(CardScroll::reveal_group(area))
            .child(field_group(1, "English", "english", &self.english, cx))
            .child(field_group(
                2,
                "Vietnamese",
                "vietnamese",
                &self.vietnamese,
                cx,
            ))
            .child(field_group(3, "Password", "password", &self.password, cx))
    }
}

impl Render for Tour {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = Card::new()
            .id("spellcheck-tour-card")
            .debug_selector(|| "spellcheck-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "spellcheck-tour-title".into())
                    .child(Headline::new("Spellcheck").size(HeadlineSize::Small)),
            );
        match self {
            Self::Fields(fields) => fields.render(card, window, cx),
            Self::Menu(editor) => card.child(CardScroll::reveal_group(
                group(0, "Spelling menu", cx)
                    .child(CardScroll::focus_target(
                        div()
                            .debug_selector(|| MENU_EDITOR.into())
                            .child(editor.clone()),
                    ))
                    .child(status(0, None, editor.read(cx).spellcheck_status(cx))),
            )),
        }
    }
}

fn spelling(enabled: bool, language: &'static str) -> Spellcheck {
    if enabled {
        Spellcheck::Language(language.into())
    } else {
        Spellcheck::Off
    }
}

fn new_area(
    label: &'static str,
    sample: &'static str,
    rows: usize,
    window: &mut Window,
    cx: &mut Context<Tour>,
) -> Entity<TextArea> {
    let area = cx.new(|cx| {
        let mut area = TextArea::new(window, cx)
            .label(label)
            .rows(rows)
            .spellcheck(spelling(true, ENGLISH));
        area.set_text(sample, cx);
        area
    });
    cx.observe(&area, |_, _, cx| cx.notify()).detach();
    area
}

fn new_field(
    label: &'static str,
    sample: &'static str,
    language: &'static str,
    window: &mut Window,
    cx: &mut Context<Tour>,
) -> Entity<TextField> {
    let field = cx.new(|cx| {
        let mut field = TextField::new(window, cx).spellcheck(spelling(true, language));
        field
            .input()
            .update(cx, |input, cx| input.set_label(label, cx));
        field.set_text(sample, cx);
        field
    });
    cx.observe(&field, |_, _, cx| cx.notify()).detach();
    field
}

fn group(index: usize, title: &'static str, cx: &App) -> Div {
    v_flex()
        .debug_selector(move || format!("{PREFIX}-group-{index}"))
        .gap(Space::S8.rems(cx))
        .child(
            div()
                .debug_selector(move || format!("{PREFIX}-group-{index}-heading"))
                .child(SectionHeader::new(title)),
        )
}

fn area_control(
    area: &Entity<TextArea>,
    selector: &'static str,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<> {
    CardScroll::focus_target(
        TextField::frame(area.focus_handle(cx).is_focused(window), cx)
            .debug_selector(move || selector.into())
            .child(area.clone()),
    )
}

fn field_group(
    index: usize,
    title: &'static str,
    field_name: &'static str,
    field: &Entity<TextField>,
    cx: &App,
) -> impl IntoElement + use<> {
    CardScroll::reveal_group(
        group(index, title, cx)
            .child(CardScroll::focus_target(
                div()
                    .debug_selector(move || format!("{PREFIX}-field-{field_name}"))
                    .child(field.clone()),
            ))
            .child(status(
                index,
                Some((field_name, title)),
                field.read(cx).spellcheck_status(cx),
            )),
    )
}

fn status(
    index: usize,
    field: Option<(&'static str, &'static str)>,
    state: SpellcheckStatus,
) -> Div {
    let label: SharedString = match state {
        SpellcheckStatus::Off => "Off".into(),
        SpellcheckStatus::Checking => "Checking for a dictionary…".into(),
        SpellcheckStatus::Available { language } => language,
        SpellcheckStatus::Unavailable { reason } => match reason {
            SpellcheckUnavailable::NoLanguage => "Unavailable (dictionary missing)",
            SpellcheckUnavailable::UnsupportedSystem => "Unavailable (unsupported system)",
            SpellcheckUnavailable::Failed => "Unavailable (checker failed)",
        }
        .into(),
    };
    let line = match field {
        Some((name, title)) => div()
            .debug_selector(move || format!("{PREFIX}-status-{name}"))
            .child(StatusLine::new(format!("{title} · {label}")).id(("spellcheck-status", index))),
        None => div().child(StatusLine::new(label).id(("spellcheck-status", index))),
    };
    div()
        .debug_selector(move || format!("{PREFIX}-group-{index}-status"))
        .child(line)
}

#[path = "../../tour_page.rs"]
mod tour_page;
