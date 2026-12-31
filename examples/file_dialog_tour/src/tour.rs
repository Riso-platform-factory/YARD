use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, PathPromptOptions,
    Render, SharedString, Styled, Window, div,
};
use std::path::PathBuf;
use yard_shell::{Extension, FileDialogError};
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, SectionHeader, Space,
    StatusLine, v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    let owner = ext.clone();
    crate::tour_page::register(
        cx,
        ext,
        "file_dialog_tour",
        "File dialogs",
        "FILE_DIALOG_TOUR",
        &["open", "open-many", "folders", "mixed", "save"],
        move |_selected_case, _window, cx| {
            let ext = &owner;

            let case = _selected_case.to_owned();
            if case.is_empty() {
                return None;
            }
            let _group = tracing::info_span!("file-dialog-tour", case).entered();
            let (label, options) = match case.as_str() {
                "open" => ("Open file", Some((true, false, false))),
                "open-many" => ("Open files", Some((true, false, true))),
                "folders" => ("Open folders", Some((false, true, true))),
                "mixed" => ("Open files and folders", Some((true, true, true))),
                "save" => ("Choose save path", None),
                _ => {
                    log::warn!(
                        "unknown FILE_DIALOG_TOUR case {case:?}; known cases: open, open-many, folders, mixed, save"
                    );
                    return None;
                }
            };
            let ext_for_card = ext.clone();
            let view: gpui::AnyView = {
                let card = cx.new(|_| Card {
                    ext: ext_for_card.clone(),
                    label,
                    options,
                    result: Outcome::Idle,
                });
                cx.new(|_| CardScroll::new(card).with_title(|_| "File dialogs".into()))
                    .into()
            };

            Some(view)
        },
    );
}

struct Card {
    ext: Extension,
    label: &'static str,
    options: Option<(bool, bool, bool)>,
    result: Outcome,
}

enum Outcome {
    Idle,
    Paths(Vec<PathBuf>),
    Cancelled,
    Error(FileDialogError),
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering file dialog card");
        let card = cx.weak_entity();
        let ext = self.ext.clone();
        let options = self.options;
        let lines: Vec<SharedString> = match &self.result {
            Outcome::Idle => Vec::new(),
            Outcome::Paths(paths) if paths.is_empty() => vec!["(no paths)".into()],
            Outcome::Paths(paths) => paths
                .iter()
                .map(|path| path.display().to_string().into())
                .collect(),
            Outcome::Cancelled => vec!["cancelled".into()],
            Outcome::Error(error) => vec![error.message(cx)],
        };
        TourCard::new()
            .debug_selector(|| "file-dialog-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "file-dialog-tour-title".into())
                    .child(Headline::new("File dialogs").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "file-dialog-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Path selection")
                            .debug_selector("file-dialog-tour-group-0-heading"),
                    )
                    .child(ActionRow::new().child(CardScroll::focus_target(
                        div().flex().self_start().debug_selector(||"choose-path".into()).child(Button::new("choose-path", self.label).on_click(move |_, cx| {
                            let card = card.clone();
                            let show_result = move |paths: Result<Option<Vec<PathBuf>>, FileDialogError>, cx: &mut App| {
                                let Some(card) = card.upgrade() else {
                                    return;
                                };
                                card.update(cx, |card, cx| {
                                    card.result = match paths {
                                        Ok(Some(paths)) => Outcome::Paths(paths),
                                        Ok(None) => Outcome::Cancelled,
                                        Err(error) => Outcome::Error(error),
                                    };
                                    cx.notify();
                                });
                            };
                            if let Some((files, directories, multiple)) = options {
                                ext.choose_paths(
                                    PathPromptOptions {
                                        files,
                                        directories,
                                        multiple,
                                        prompt: None,
                                    },
                                    cx,
                                    show_result,
                                );
                            } else if let Some(home) = dirs::home_dir() {
                                ext.choose_new_path(
                                    &home,
                                    Some("Untitled.txt"),
                                    cx,
                                    move |path, cx| {
                                        show_result(path.map(|path| path.map(|path| vec![path])), cx);
                                    },
                                );
                            } else {
                                log::error!("could not find the home directory for the save tour");
                                show_result(Err(FileDialogError::Failed), cx);
                            }
                        })),
                    )))
                    .child(
                        v_flex()
                            .debug_selector(|| "file-dialog-tour-group-0-status".into())
                            .gap(Space::S4.rems(cx))
                            .children(
                                lines
                                    .is_empty()
                                    .then(|| StatusLine::new("No paths chosen yet")),
                            )
                            .children(lines.into_iter().enumerate().map(
                                |(index, line)| {
                                    StatusLine::new(line).id(("file-dialog-result", index))
                                },
                            )),
                    ),
            ))
    }
}
