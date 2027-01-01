use super::{RecentDocument, clear_recent_documents, open_recent_document, recent_documents};
use crate::{Extension, shell};
use gpui::{
    App, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Role,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
    WindowId, div, prelude::FluentBuilder as _, rems,
};
use std::{
    collections::HashMap,
    ffi::OsStr,
    fmt::Write as _,
    path::{Path, PathBuf},
};
use yard_i18n::t;
use yard_ui::{
    Button, Divider, Headline, HeadlineSize, Label, LabelSize, List, ListItem, ModalSurface,
    ModalView, Space, TextColor, h_flex,
};

#[doc(hidden)]
pub struct RecentPickerSnapshot {
    pub items: Vec<RecentPickerItem>,
    pub clear_label: String,
}

#[doc(hidden)]
#[derive(Clone)]
pub struct RecentPickerItem {
    pub id: u64,
    pub label: String,
    pub parent_hint: Option<String>,
}

#[derive(Default)]
struct TestPickers(HashMap<WindowId, WeakEntity<RecentPicker>>);

impl Global for TestPickers {}

#[doc(hidden)]
pub fn recent_picker_snapshot(window: &Window, cx: &App) -> Option<RecentPickerSnapshot> {
    let view = cx
        .try_global::<TestPickers>()?
        .0
        .get(&window.window_handle().window_id())?
        .upgrade()?;
    Some(RecentPickerSnapshot {
        items: view.read(cx).items.clone()?,
        clear_label: t(cx, "yard_shell.recent.clear").to_string(),
    })
}

pub(super) fn toggle(window: &mut Window, cx: &mut App) {
    Extension::shell().toggle_modal(window, cx, RecentPicker::new);
}

struct RecentPicker {
    focus: FocusHandle,
    items: Option<Vec<RecentPickerItem>>,
    selected: usize,
    rows: Vec<(FocusHandle, Subscription)>,
    scroll: ScrollHandle,
}

impl RecentPicker {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        if cx.is_test() {
            let view = cx.weak_entity();
            let pickers = &mut cx.default_global::<TestPickers>().0;
            pickers.retain(|_, view| view.upgrade().is_some());
            pickers.insert(window.window_handle().window_id(), view);
        }
        let entries = recent_documents(cx);
        cx.spawn_in(window, async move |view, cx| {
            let mut entries = entries.await;
            // Fails only when the view or window has gone.
            cx.update(|window, cx| {
                // Fails only when the picker view has gone.
                view.update(cx, |view, cx| {
                    entries.retain(|entry| {
                        shell::document_file_handler(cx, &entry.extension, &entry.path).is_some()
                    });
                    view.items = Some(picker_items(&entries));
                    view.rows = (0..entries.len())
                        .map(|index| {
                            let focus = cx.focus_handle();
                            let subscription = cx.on_focus(&focus, window, move |view, _, cx| {
                                view.selected = index;
                                view.scroll.scroll_to_item(index);
                                cx.notify();
                            });
                            (focus, subscription)
                        })
                        .collect();
                    if view.focus.is_focused(window)
                        && let Some((first, _)) = view.rows.first()
                    {
                        first.focus(window, cx);
                    }
                    cx.notify();
                })
                .ok();
            })
            .ok();
        })
        .detach();
        Self {
            focus: cx.focus_handle(),
            items: None,
            selected: 0,
            rows: Vec::new(),
            scroll: ScrollHandle::new(),
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified()
            || !matches!(event.keystroke.key.as_str(), "enter" | "space")
        {
            return;
        }
        if let Some(index) = self
            .rows
            .iter()
            .position(|(focus, _)| focus.is_focused(window))
            && let Some(items) = &self.items
        {
            choose(items[index].id, window, cx);
            cx.stop_propagation();
        }
    }
}

fn choose(id: u64, window: &mut Window, cx: &mut App) {
    Extension::shell().hide_modal(window, cx);
    open_recent_document(cx, id);
}

impl EventEmitter<DismissEvent> for RecentPicker {}
impl ModalView for RecentPicker {}

impl Focusable for RecentPicker {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for RecentPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let padding = Space::S12.rems(cx);
        let title = t(cx, "yard_shell.recent.title");
        div()
            .id("recent-picker")
            .role(Role::Dialog)
            .aria_label(title.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(
                ModalSurface::new()
                    .w(rems(30.))
                    .max_w_full()
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .px(padding)
                            .py(Space::S8.rems(cx))
                            .child(Headline::new(title).size(HeadlineSize::Small)),
                    )
                    .child(Divider::horizontal())
                    .when_some(self.items.as_ref(), |surface, items| {
                        if items.is_empty() {
                            surface.child(
                                div().p(padding).child(
                                    List::new().empty_message(t(cx, "yard_shell.recent.empty")),
                                ),
                            )
                        } else {
                            surface.child(self.rows(items, cx))
                        }
                    })
                    .child(Divider::horizontal())
                    .child(
                        h_flex()
                            .justify_end()
                            .px(padding)
                            .py(Space::S8.rems(cx))
                            .child(
                                div().debug_selector(|| "RECENT-PICKER-CLEAR".into()).child(
                                    Button::new("recent-clear", t(cx, "yard_shell.recent.clear"))
                                        .on_click(|window, cx| {
                                            Extension::shell().hide_modal(window, cx);
                                            clear_recent_documents(cx);
                                        }),
                                ),
                            ),
                    ),
            )
    }
}

impl RecentPicker {
    fn rows(&self, items: &[RecentPickerItem], cx: &App) -> impl IntoElement {
        let rows = div()
            .id("recent-picker-results")
            .role(Role::ListBox)
            .max_h(rems(16.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .py(Space::S4.rems(cx))
            .children(items.iter().enumerate().map(|(index, item)| {
                let id = item.id;
                let label: gpui::SharedString = item.label.clone().into();
                let accessible_label = item.parent_hint.as_ref().map_or_else(
                    || label.clone(),
                    |parent| format!("{label}, {parent}").into(),
                );
                div()
                    .debug_selector(move || format!("RECENT-PICKER-ROW-{index}"))
                    .child(
                        ListItem::new(("recent", index))
                            .inset(true)
                            .aria_role(Role::ListBoxOption)
                            .aria_label(accessible_label)
                            .aria_selected(index == self.selected)
                            .track_focus(&self.rows[index].0)
                            .on_click(move |window, cx| choose(id, window, cx))
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(Space::S8.rems(cx))
                                    .justify_between()
                                    .child(div().min_w_0().truncate().child(Label::new(label)))
                                    .when_some(item.parent_hint.clone(), |row, hint| {
                                        row.child(
                                            div().min_w_0().truncate().child(
                                                Label::new(hint)
                                                    .size(LabelSize::Small)
                                                    .color(TextColor::Muted),
                                            ),
                                        )
                                    }),
                            ),
                    )
            }));
        List::navigation(rows, false)
    }
}

fn picker_items(entries: &[RecentDocument]) -> Vec<RecentPickerItem> {
    let names: Vec<_> = entries
        .iter()
        .map(|entry| entry.path.file_name().unwrap_or_default())
        .collect();
    let mut labels: Vec<_> = names
        .iter()
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    if names.iter().enumerate().any(|(index, name)| {
        names
            .iter()
            .enumerate()
            .skip(index + 1)
            .any(|(other, candidate)| name != candidate && labels[index] == labels[other])
    }) {
        // Encode literal backslashes as well so the printed escape spelling
        // can't collide with a filename that contains it.
        labels = names.iter().map(|name| escaped_name(name)).collect();
    }
    let escape_parents = entries.iter().enumerate().any(|(index, entry)| {
        entries
            .iter()
            .enumerate()
            .skip(index + 1)
            .any(|(other, candidate)| {
                labels[index] == labels[other]
                    && hint_depth(&entry.path, &candidate.path, false).is_none()
            })
    });
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let depth = entries
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index && labels[*other] == labels[index])
                .try_fold(0, |depth, (_, other)| {
                    Some(depth.max(hint_depth(&entry.path, &other.path, escape_parents)?))
                });
            let parent_hint = match depth {
                Some(0) => None,
                Some(depth) => Some(display_parent(&entry.path, depth, escape_parents)),
                None => Some(escaped_name(entry.path.as_os_str())),
            };
            RecentPickerItem {
                id: entry.id,
                label: labels[index].clone(),
                parent_hint,
            }
        })
        .collect()
}

fn display_parent(path: &Path, depth: usize, escape: bool) -> String {
    let suffix = parent_suffix(path, depth);
    if escape {
        escaped_name(suffix.as_os_str())
    } else {
        suffix.to_string_lossy().into_owned()
    }
}

fn parent_suffix(path: &Path, depth: usize) -> PathBuf {
    let tail: Vec<_> = path
        .parent()
        .into_iter()
        .flat_map(|parent| parent.components())
        .rev()
        .take(depth)
        .collect();
    tail.into_iter().rev().collect()
}

fn hint_depth(path: &Path, other: &Path, escape: bool) -> Option<usize> {
    let components = path
        .parent()
        .map_or(0, |parent| parent.components().count());
    (1..=components)
        .find(|&depth| display_parent(path, depth, escape) != display_parent(other, depth, escape))
}

#[cfg(unix)]
fn escaped_name(name: &OsStr) -> String {
    use std::os::unix::ffi::OsStrExt as _;

    let mut escaped = String::new();
    for chunk in name.as_bytes().utf8_chunks() {
        escaped.push_str(&chunk.valid().replace('\\', "\\\\"));
        for byte in chunk.invalid() {
            // Writing to a String cannot fail.
            write!(escaped, "\\x{byte:02x}").ok();
        }
    }
    escaped
}

#[cfg(windows)]
fn escaped_name(name: &OsStr) -> String {
    use std::os::windows::ffi::OsStrExt as _;

    let mut escaped = String::new();
    for character in char::decode_utf16(name.encode_wide()) {
        match character {
            Ok('\\') => escaped.push_str("\\\\"),
            Ok(character) => escaped.push(character),
            Err(error) => {
                // Writing to a String cannot fail.
                write!(escaped, "\\u{{{:04x}}}", error.unpaired_surrogate()).ok();
            }
        }
    }
    escaped
}
