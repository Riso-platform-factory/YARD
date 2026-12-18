//! Review cases for the extension clipboard and drag-and-drop controls.
#![cfg(feature = "dev")]

use gpui::{
    AnyView, App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window,
    accesskit::{Live, Role},
    div, relative,
};
use std::{cell::Cell, rc::Rc};
use yard_shell::{ClipboardKind, ClipboardRefusal, ClipboardValue, Extension};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, Label, ListItem, SectionHeader,
    Space, StatusLine,
    drag_drop::{
        ComponentDragSource, ComponentDropTarget, ComponentDropped, DragPayload, FileDropTarget,
        FilesDropped,
    },
    v_flex,
};

const VARIABLE: &str = "CLIPBOARD_TOUR";
const ANY_FILES: &str = "clipboard-tour-any-files";
const IMAGES_ONLY: &str = "clipboard-tour-images-only";
const FILES_AND_FOLDERS: &str = "clipboard-tour-files-and-folders";
const LEFT: &str = "clipboard-tour-left";
const RIGHT: &str = "clipboard-tour-right";
const REFUSING: &str = "clipboard-tour-refusing";
const ITEM: &str = "clipboard-tour-item-0";
const ITEM_LABEL: &str = "Sample item";
const PREVIEW: &str = "clipboard-tour-preview";

#[derive(Clone, Copy)]
enum Case {
    Clipboard,
    Drop,
    Drag,
}

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "clipboard_dnd_tour",
        "Clipboard and drag",
        "CLIPBOARD_TOUR",
        &["clipboard", "drop", "drag"],
        move |_selected_case, _window, cx| {
            let extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let _span = tracing::info_span!("clipboard-tour-init").entered();
            let case = match value.to_str() {
                Some("clipboard") => Case::Clipboard,
                Some("drop") => Case::Drop,
                Some("drag") => Case::Drag,
                _ => {
                    log::warn!("Unknown {VARIABLE} case");
                    tracing::warn!(variable = VARIABLE, "unknown clipboard tour case");
                    return None;
                }
            };
            let owner = extension.clone();
            let view: gpui::AnyView = {
                let content: AnyView = match case {
                    Case::Clipboard => cx
                        .new(|_| Clipboard {
                            owner: owner.clone(),
                            status: [
                                "Ready to copy or paste".into(),
                                "Ready to copy or paste".into(),
                                "Ready to copy or paste".into(),
                            ],
                        })
                        .into(),
                    Case::Drop => cx.new(|cx| FileTargets::new(&owner, cx)).into(),
                    Case::Drag => cx.new(Board::new).into(),
                };
                let card = cx.new(|_| Tour(content));
                cx.new(|_| CardScroll::new(card).with_title(|_| "Clipboard and drag".into()))
                    .into()
            };

            tracing::debug!("placed the clipboard and drag tour card");
            Some(view)
        },
    );
}

struct Tour(AnyView);

impl Render for Tour {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Card::new()
            .id("clipboard-tour-card")
            .debug_selector(|| "clipboard-tour-card".into())
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "clipboard-tour-title".into())
                    .child(Headline::new("Clipboard and drag").size(HeadlineSize::Small)),
            )
            .child(self.0.clone())
    }
}

fn group(
    index: usize,
    title: &'static str,
    content: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let heading = [
        "clipboard-tour-group-0-heading",
        "clipboard-tour-group-1-heading",
        "clipboard-tour-group-2-heading",
    ][index];
    CardScroll::reveal_group(
        v_flex()
            .debug_selector(move || format!("clipboard-tour-group-{index}"))
            .gap(Space::S8.rems(cx))
            .child(SectionHeader::new(title).debug_selector(heading))
            .child(content),
    )
}

fn status(index: usize, text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .debug_selector(move || format!("clipboard-tour-group-{index}-status"))
        .child(StatusLine::new(text).id(("clipboard-status", index)))
}

fn selected(id: &'static str, content: impl IntoElement) -> gpui::Div {
    div().debug_selector(move || id.into()).child(content)
}

struct Clipboard {
    owner: Extension,
    status: [SharedString; 3],
}

struct ClipboardGroup {
    title: &'static str,
    kind: ClipboardKind,
    copy: (&'static str, &'static str),
    paste: (&'static str, &'static str),
}

const CLIPBOARD_GROUPS: [ClipboardGroup; 3] = [
    ClipboardGroup {
        title: "Text",
        kind: ClipboardKind::Text,
        copy: ("clipboard-tour-copy-text", "Copy text"),
        paste: ("clipboard-tour-paste-text", "Paste text"),
    },
    ClipboardGroup {
        title: "Image",
        kind: ClipboardKind::Image,
        copy: ("clipboard-tour-copy-image", "Copy image"),
        paste: ("clipboard-tour-paste-image", "Paste image"),
    },
    ClipboardGroup {
        title: "Files",
        kind: ClipboardKind::Files,
        copy: ("clipboard-tour-copy-files", "Copy files"),
        paste: ("clipboard-tour-paste-files", "Paste files"),
    },
];

fn clipboard_fixture(kind: ClipboardKind) -> ClipboardValue {
    match kind {
        ClipboardKind::Text => ClipboardValue::Text("Xin chào, tiếng Việt! 🦑".into()),
        ClipboardKind::Image => ClipboardValue::Image(include_bytes!("tile.png").as_slice().into()),
        ClipboardKind::Files => {
            ClipboardValue::Files([std::env::temp_dir().join("clipboard-tour-sample.png")].into())
        }
    }
}

fn refusal(reason: ClipboardRefusal) -> &'static str {
    match reason {
        ClipboardRefusal::Unavailable => "unavailable",
        ClipboardRefusal::TooLarge => "too large",
        ClipboardRefusal::Invalid => "invalid value",
    }
}

fn paste_status(value: ClipboardValue) -> SharedString {
    match value {
        ClipboardValue::Text(text) => {
            format!("{} characters · {text}", text.chars().count()).into()
        }
        ClipboardValue::Image(bytes) => format!("Pasted PNG image ({} bytes)", bytes.len()).into(),
        ClipboardValue::Files(paths) => format!("Pasted {}", file_count(paths.len())).into(),
    }
}

impl Render for Clipboard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap(Space::S12.rems(cx))
            .children(CLIPBOARD_GROUPS.iter().enumerate().map(|(index, section)| {
                let kind = section.kind;
                let (id, label) = section.copy;
                let tour = cx.weak_entity();
                let copy = gpui::div()
                    .flex()
                    .self_start()
                    .debug_selector(|| id.to_string())
                    .child(Button::new(id, label).on_click(move |_, cx| {
                        let _ = tour.update(cx, |tour, cx| {
                            tour.status[index] =
                                match tour.owner.write_clipboard(cx, clipboard_fixture(kind)) {
                                    Ok(()) => "Sent to the clipboard".into(),
                                    Err(reason) => format!("{label}: {}", refusal(reason)).into(),
                                };
                            cx.notify();
                        });
                    }))
                    .into_any_element();
                let copy = CardScroll::focus_target(selected(id, copy));
                let (id, label) = section.paste;
                let tour = cx.weak_entity();
                let paste = gpui::div()
                    .flex()
                    .self_start()
                    .debug_selector(|| id.to_string())
                    .child(Button::new(id, label).on_click(move |_, cx| {
                        let _ = tour.update(cx, |tour, cx| {
                            tour.status[index] = match tour.owner.read_clipboard(cx, kind) {
                                Ok(Some(value)) => paste_status(value),
                                Ok(None) => "The clipboard has nothing of this kind".into(),
                                Err(reason) => format!("{label}: {}", refusal(reason)).into(),
                            };
                            cx.notify();
                        });
                    }))
                    .into_any_element();
                let paste = CardScroll::focus_target(selected(id, paste));
                group(
                    index,
                    section.title,
                    v_flex()
                        .gap(Space::S4.rems(cx))
                        .child(ActionRow::new().child(copy).child(paste))
                        .child(status(index, self.status[index].clone())),
                    cx,
                )
            }))
    }
}

fn file_count(count: usize) -> String {
    if count == 1 {
        "1 file".into()
    } else {
        format!("{count} files")
    }
}

struct FileTargets {
    targets: [Entity<FileDropTarget>; 3],
    counts: [Option<usize>; 3],
}

impl FileTargets {
    fn new(owner: &Extension, cx: &mut Context<Self>) -> Self {
        let targets = [
            FileDropTarget::new(ANY_FILES, "Any files"),
            FileDropTarget::new(IMAGES_ONLY, "Images only").with_suffixes(["png", "jpg"]),
            FileDropTarget::new(FILES_AND_FOLDERS, "Files and folders").with_folders(true),
        ]
        .map(|target| {
            let owner = owner.clone();
            cx.new(|_| {
                target.with_chooser(move |options, cx, reply| {
                    owner.choose_paths(options, cx, reply);
                })
            })
        });
        for (index, target) in targets.iter().enumerate() {
            cx.subscribe(target, move |tour, _, event: &FilesDropped, cx| {
                tour.counts[index] = Some(event.paths.len());
                cx.notify();
            })
            .detach();
        }
        Self {
            targets,
            counts: [None; 3],
        }
    }
}

impl Render for FileTargets {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().gap(Space::S12.rems(cx)).children(
            [
                (ANY_FILES, "Unrestricted file types"),
                (IMAGES_ONLY, "PNG and JPG files"),
                (FILES_AND_FOLDERS, "Folder support"),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (id, title))| {
                let summary = self.counts[index].map_or_else(
                    || "No batches accepted".into(),
                    |count| format!("Last accepted batch: {}", file_count(count)),
                );
                let target = CardScroll::focus_target(selected(id, self.targets[index].clone()));
                group(
                    index,
                    title,
                    v_flex()
                        .gap(Space::S4.rems(cx))
                        .child(target)
                        .child(status(index, summary)),
                    cx,
                )
            }),
        )
    }
}

struct BoardItem;
type ItemSource = Entity<ComponentDragSource<BoardItem>>;

struct Board {
    targets: [Entity<ComponentDropTarget>; 2],
    lists: [Entity<DragList>; 2],
    sources: [ItemSource; 2],
    cancellation: Option<u64>,
    revision: u64,
}

impl Board {
    fn new(cx: &mut Context<Self>) -> Self {
        let pending = Rc::new(Cell::new(false));
        let refusing = cx.new(|_| {
            ComponentDropTarget::new(REFUSING, "Refusing column")
                .accepts::<BoardItem>()
                .with_drop_check({
                    let pending = pending.clone();
                    move |_| {
                        pending.set(false);
                        Err("This column refuses the item")
                    }
                })
        });
        let lists = [
            cx.new(|_| DragList {
                item: None,
                refusing: None,
            }),
            cx.new(|_| DragList {
                item: None,
                refusing: Some(refusing),
            }),
        ];
        let targets = [(LEFT, "Left list"), (RIGHT, "Right list")].map(|(id, label)| {
            let index = usize::from(id == RIGHT);
            cx.new(|_| {
                ComponentDropTarget::new(id, label)
                    .accepts::<BoardItem>()
                    .with_content(lists[index].clone().into())
                    .with_drop_check({
                        let pending = pending.clone();
                        move |_| {
                            pending.set(false);
                            Ok::<(), SharedString>(())
                        }
                    })
            })
        });
        let sources = [targets[1].clone(), targets[0].clone()].map(|destination| {
            let board = cx.weak_entity();
            let pending = pending.clone();
            let handle = cx.new(|_| ItemHandle);
            cx.new(|_| {
                ComponentDragSource::new(
                    DragPayload::<BoardItem>::new(ITEM, "tour-item"),
                    move |_, _, cx| {
                        pending.set(true);
                        let _ = board.update(cx, |board, cx| {
                            board.cancellation = None;
                            cx.notify();
                        });
                        let (board, pending) = (board.clone(), pending.clone());
                        cx.new(|cx| {
                            // The preview is released on both delivery and cancellation.
                            // Destination checks clear the pending flag before either drop result.
                            cx.on_release(move |_, cx| {
                                if pending.replace(false) {
                                    let _ = board.update(cx, |board, cx| {
                                        board.revision = board.revision.wrapping_add(1);
                                        board.cancellation = Some(board.revision);
                                        cx.notify();
                                    });
                                }
                            })
                            .detach();
                            ItemPreview
                        })
                        .into()
                    },
                )
                .with_content(handle.into())
                .with_move_targets([destination])
            })
        });
        lists[0].update(cx, |list, cx| {
            list.item = Some(sources[0].clone());
            cx.notify();
        });
        for (index, target) in targets.iter().enumerate() {
            cx.subscribe(target, move |board, _, event: &ComponentDropped, cx| {
                if event.payload_id == ITEM {
                    board.lists[1 - index].update(cx, |list, cx| {
                        list.item = None;
                        cx.notify();
                    });
                    board.lists[index].update(cx, |list, cx| {
                        list.item = Some(board.sources[index].clone());
                        cx.notify();
                    });
                    board.cancellation = None;
                    cx.notify();
                }
            })
            .detach();
        }
        Self {
            targets,
            lists,
            sources,
            cancellation: None,
            revision: 0,
        }
    }
}

impl Render for Board {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let column = |id, index: usize| {
            selected(id, self.targets[index].clone())
                .w(Space::S48.rems(cx) * 4.)
                .max_w(relative(1.))
        };
        let feedback = match self.cancellation {
            Some(revision) => div()
                .id(("clipboard-tour-cancelled", revision))
                .role(Role::Status)
                .a11y_synthetic_children(|builder| {
                    let node = builder.parent_node();
                    node.set_live(Live::Polite);
                    node.set_label("Drag cancelled");
                    node.set_value("Drag cancelled");
                })
                .child(status(0, "Drag cancelled"))
                .into_any_element(),
            None => status(0, "Drag the item or use Move to…").into_any_element(),
        };
        group(
            0,
            "Move between lists",
            v_flex()
                .gap(Space::S4.rems(cx))
                .child(
                    ActionRow::new()
                        .child(column(LEFT, 0))
                        .child(column(RIGHT, 1)),
                )
                .child(feedback),
            cx,
        )
    }
}

struct DragList {
    item: Option<ItemSource>,
    refusing: Option<Entity<ComponentDropTarget>>,
}

impl Render for DragList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .gap(Space::S8.rems(cx))
            .child(
                v_flex().w_full().min_h(Space::S48.rems(cx) * 2.).children(
                    self.item
                        .iter()
                        .map(|item| CardScroll::focus_target(selected(ITEM, item.clone()))),
                ),
            )
            .children(
                self.refusing
                    .iter()
                    .map(|target| selected(REFUSING, target.clone())),
            )
    }
}

struct ItemHandle;

impl Render for ItemHandle {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        selected(
            "clipboard-tour-item-0/handle",
            ListItem::new("clipboard-tour-row")
                .selectable(false)
                .child(Label::new(ITEM_LABEL)),
        )
    }
}

struct ItemPreview;

impl Render for ItemPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        yard_ui::raised_frame(selected(PREVIEW, Label::new(ITEM_LABEL)), cx)
            .px(Space::S8.rems(cx))
            .py(Space::S4.rems(cx))
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
