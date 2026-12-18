//! Exercises printing and PDF export with a fixed rich-text sample.
#![cfg(feature = "dev")]

use std::{cell::Cell, path::PathBuf, rc::Rc};

use gpui::{
    App, AppContext as _, Context, Div, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div,
};
use tempfile::TempDir;
use yard_shell::{Extension, PdfDestination, PdfExportResult, PrintFailure, PrintResult};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, Label, RichText, SectionHeader,
    Space, StatusLine,
    print_layout::{Paper, PrintDocument, PrintOptions, layout},
    v_flex,
};

const VARIABLE: &str = "PRINTING_TOUR";
const PREFIX: &str = "printing-tour";
const CARD: &str = "printing-tour-card";
const SAMPLE: &str = "printing-tour-sample";

#[derive(Clone, Copy)]
enum Case {
    Export,
    Print,
    Refused,
    Quit,
}

struct Tour {
    case: Case,
    extension: Extension,
    exports: Option<Rc<Exports>>,
    busy: bool,
    status: SharedString,
}

struct Exports {
    folder: TempDir,
    number: Cell<usize>,
}

struct TempRoot(PathBuf);

impl Global for TempRoot {}

#[doc(hidden)]
pub fn set_temp_root_for_test(cx: &mut App, root: PathBuf) {
    cx.set_global(TempRoot(root));
}

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "printing_tour",
        "Printing",
        "PRINTING_TOUR",
        &["export", "print", "refused", "quit"],
        move |_selected_case, _window, cx| {
            let extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let case = match value.to_str() {
                Some("export") => Case::Export,
                Some("print") => Case::Print,
                Some("refused") => Case::Refused,
                Some("quit") => Case::Quit,
                _ => {
                    log::warn!("Unknown {VARIABLE} case");
                    tracing::warn!("Unknown {VARIABLE} case");
                    return None;
                }
            };

            let _group = tracing::info_span!("printing-tour-init").entered();
            let owner = extension.clone();
            let view: gpui::AnyView = {
                let card = cx.new(|_| Tour {
                    case,
                    extension: owner.clone(),
                    exports: None,
                    busy: false,
                    status: "Ready".into(),
                });
                cx.new(|_| CardScroll::new(card).with_title(|_| "Printing".into()))
                    .into()
            };

            tracing::debug!("placed the tour card");
            Some(view)
        },
    );
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (heading, actions) = match self.case {
            Case::Export => (
                "PDF export",
                ActionRow::new()
                    .child(self.export_button(
                        "printing-tour-export-a4",
                        "Export A4",
                        Paper::A4,
                        cx,
                    ))
                    .child(self.export_button(
                        "printing-tour-export-letter",
                        "Export Letter",
                        Paper::Letter,
                        cx,
                    )),
            ),
            Case::Quit => (
                "Export at quit",
                ActionRow::new().child(self.export_button(
                    "printing-tour-export-long",
                    "Export a long document",
                    Paper::A4,
                    cx,
                )),
            ),
            Case::Print => (
                "System printing",
                ActionRow::new().child(self.print_button(cx)),
            ),
            Case::Refused => (
                "Unsupported characters",
                ActionRow::new()
                    .child(self.export_button(
                        "printing-tour-export-a4",
                        "Export A4",
                        Paper::A4,
                        cx,
                    ))
                    .child(self.print_button(cx)),
            ),
        };

        let mut controls = group(1, heading, cx).child(actions).child(
            div()
                .debug_selector(|| format!("{PREFIX}-group-1-status"))
                .child(StatusLine::new(self.status.clone())),
        );
        if matches!(self.case, Case::Export) {
            controls = controls.child(Label::caption(format!(
                "Folder: {}",
                self.exports
                    .as_ref()
                    .map(|exports| exports.folder.path().display().to_string())
                    .unwrap_or_else(|| "Created on first export".to_owned())
            )));
        }

        Card::new()
            .id(CARD)
            .debug_selector(|| CARD.into())
            .child(
                div()
                    .debug_selector(|| format!("{PREFIX}-title"))
                    .child(Headline::new("Printing").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                group(0, "Sample", cx).child(
                    v_flex()
                        .debug_selector(|| SAMPLE.into())
                        .gap(Space::S8.rems(cx))
                        .child(CardScroll::focus_target(sample_intro()))
                        .child(sample_body(RichText::new(), self.case)),
                ),
            ))
            .child(CardScroll::reveal_group(controls))
    }
}

impl Tour {
    fn export_button(
        &self,
        id: &'static str,
        label: &'static str,
        paper: Paper,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let tour = cx.weak_entity();
        CardScroll::focus_target(
            div().debug_selector(move || id.into()).child(
                Button::new(id, label)
                    .disabled(self.busy)
                    .on_click(move |window, cx| {
                        let _ = tour.update(cx, |tour, cx| tour.export(paper, window, cx));
                    }),
            ),
        )
    }

    fn print_button(&self, cx: &Context<Self>) -> impl IntoElement {
        const ID: &str = "printing-tour-print";
        let tour = cx.weak_entity();
        CardScroll::focus_target(
            div().debug_selector(|| ID.into()).child(
                Button::new(ID, "Print")
                    .disabled(self.busy)
                    .on_click(move |window, cx| {
                        let _ = tour.update(cx, |tour, cx| tour.print(window, cx));
                    }),
            ),
        )
    }

    fn export(&mut self, paper: Paper, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.exports.is_none() {
            let mut builder = tempfile::Builder::new();
            builder.prefix("yard-pdf-");
            let folder = match cx.try_global::<TempRoot>() {
                Some(root) => builder.tempdir_in(&root.0),
                None => builder.tempdir(),
            };
            let Ok(mut folder) = folder else {
                log::error!("Could not create the printing tour's temporary directory");
                tracing::error!("Could not create the printing tour's temporary directory");
                self.status = "Could not create export folder".into();
                cx.notify();
                return;
            };
            // The quit case leaves its output available after the application exits.
            if matches!(self.case, Case::Quit) {
                folder.disable_cleanup(true);
            }
            let exports = Rc::new(Exports {
                folder,
                number: Cell::new(0),
            });
            self.exports = Some(exports);
        }
        self.set_pending("Exporting", cx);
        let exports = self
            .exports
            .as_ref()
            .expect("export folder created")
            .clone();
        let number = exports.number.get() + 1;
        exports.number.set(number);
        let size = match paper {
            Paper::A4 => "a4",
            Paper::Letter => "letter",
        };
        let file_name = format!("{size}-{number}.pdf");
        let tour = cx.weak_entity();
        let quitting = matches!(self.case, Case::Quit);
        let document = if quitting {
            long_document()
        } else {
            PrintDocument::from_rich_text(&sample(self.case))
        };
        self.extension.export_pdf(
            document,
            PrintOptions {
                paper,
                page_numbers: true,
            },
            PdfDestination::Path(exports.folder.path().join(&file_name)),
            window,
            cx,
            move |result, cx| {
                let status = match result {
                    PdfExportResult::Saved { pages } => {
                        let unit = if pages == 1 { "page" } else { "pages" };
                        if quitting {
                            format!("Saved, {pages} {unit}").into()
                        } else {
                            format!("Saved, {pages} {unit} · {file_name}").into()
                        }
                    }
                    PdfExportResult::Cancelled => "Cancelled".into(),
                    PdfExportResult::Unavailable => "Unavailable".into(),
                    PdfExportResult::Refused(reason) => {
                        tracing::info!("Export refused");
                        reason.to_string().into()
                    }
                    PdfExportResult::Failed(reason) => {
                        if quitting {
                            "Failed".into()
                        } else {
                            reason.to_string().into()
                        }
                    }
                };
                let _ = tour.update(cx, |tour, cx| tour.set_complete(status, cx));
                // Keep the destination directory alive until the writer finishes.
                drop(exports);
            },
        );
    }

    fn print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.set_pending("Preparing to print", cx);
        let tour = cx.weak_entity();
        let case = self.case;
        let options = PrintOptions {
            paper: Paper::A4,
            page_numbers: true,
        };
        self.extension.print(
            PrintDocument::from_rich_text(&sample(case)),
            options,
            window,
            cx,
            move |result, cx| {
                // A missing backend returns before layout. Show the sample's
                // actual layout refusal on these systems as well.
                let result = if result == PrintResult::Unavailable && matches!(case, Case::Refused)
                {
                    match layout(&PrintDocument::from_rich_text(&sample(case)), options) {
                        Ok(_) => result,
                        Err(reason) => PrintResult::Failed(PrintFailure::Refused(reason)),
                    }
                } else {
                    result
                };
                let status = match result {
                    PrintResult::HandedOff => "Handed off".into(),
                    PrintResult::Cancelled => "Cancelled".into(),
                    PrintResult::Incomplete => "Incomplete".into(),
                    PrintResult::Unavailable => "Unavailable".into(),
                    PrintResult::Failed(reason) => {
                        if matches!(reason, PrintFailure::Refused(_)) {
                            tracing::info!("Print refused");
                        }
                        reason.to_string().into()
                    }
                };
                let _ = tour.update(cx, |tour, cx| tour.set_complete(status, cx));
            },
        );
    }

    fn set_pending(&mut self, status: &'static str, cx: &mut Context<Self>) {
        self.busy = true;
        self.status = status.into();
        cx.notify();
    }

    fn set_complete(&mut self, status: SharedString, cx: &mut Context<Self>) {
        self.busy = false;
        self.status = status;
        cx.notify();
    }
}

fn group(index: usize, heading: &'static str, cx: &App) -> Div {
    v_flex()
        .debug_selector(move || format!("{PREFIX}-group-{index}"))
        .gap(Space::S8.rems(cx))
        .child(
            div()
                .debug_selector(move || format!("{PREFIX}-group-{index}-heading"))
                .child(SectionHeader::new(heading)),
        )
}

fn sample(case: Case) -> RichText {
    sample_body(sample_intro().text("\n\n"), case)
}

fn sample_intro() -> RichText {
    sample_intro_into(RichText::new().id(SAMPLE))
}

fn sample_intro_into(text: RichText) -> RichText {
    text.bold("A morning at the market")
        .text("\n")
        .italic("Một buổi sáng ở chợ")
        .text("\n\n")
        .text("This sample uses ")
        .code("cargo test")
        .text(" and includes a ")
        .link("sample link", "https://example.com/")
        .text(".")
}

fn sample_body(text: RichText, case: Case) -> RichText {
    let text = text.text(
        "Early on Saturday, vendors unfold their awnings along the square. The first baskets \
             hold pale green guavas, crisp cucumbers, and bunches of herbs still wet from washing. \
             A baker wheels a rack of warm loaves into the lane, and the smell drifts across to \
             the stall where a pot of tea is brewing. Two neighbours stop to compare shopping \
             lists before taking different routes between the tables. Across the square, a tailor \
             sets out a row of coloured threads, leaving room for customers to spread out the \
             garments they have brought to mend. As the sun climbs, the shade moves from one row \
             of stalls to the next. People gather under the last broad awning to finish their tea \
             before walking home with bread, vegetables, and paper bags of ripe fruit.",
    );
    match case {
        Case::Refused => text.text(" 🦀"), // ui-rules: inline rich text emoji fixture
        Case::Export | Case::Print | Case::Quit => text,
    }
}

// Repeat the real styled sample; layout and PDF writing supply all of the work.
fn long_document() -> PrintDocument {
    let mut text = RichText::new();
    // Nine pages of real work, sized to finish within the quit wait limit.
    for _ in 0..30 {
        text = sample_body(sample_intro_into(text).text("\n\n"), Case::Export).text("\n\n");
    }
    PrintDocument::from_rich_text(&text)
}

#[path = "../../tour_page.rs"]
mod tour_page;
