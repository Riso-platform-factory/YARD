use super::{RecentDocument, clear_recent_documents, open_recent_document, recent_documents};
use crate::{Extension, shell};
use gpui::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Global, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, rems,
};
#[cfg(any(test, feature = "test-support"))]
use gpui::{WeakEntity, WindowId};
#[cfg(any(test, feature = "test-support"))]
use std::collections::HashMap;
use std::{
    ffi::OsStr,
    fmt::Write as _,
    path::{Path, PathBuf},
};
use yard_i18n::t;
use yard_ui::{
    Button, Divider, Headline, HeadlineSize, ModalSurface, ModalView, Picker, PickerEvent,
    PickerItem, Space, h_flex,
};

struct LocaleChanged;
impl Global for LocaleChanged {}

fn ensure_locale_observer(cx: &mut App) {
    if !cx.has_global::<LocaleChanged>() {
        cx.set_global(LocaleChanged);
        yard_i18n::on_locale_change(cx, |cx| cx.set_global(LocaleChanged));
    }
}

fn empty_message(items: Option<&[RecentPickerItem]>, cx: &App) -> SharedString {
    match items {
        None => "".into(),
        Some([]) => t(cx, "yard_shell.recent.empty"),
        Some(_) => t(cx, "yard_ui.no_items"),
    }
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub struct RecentPickerSnapshot {
    pub items: Vec<RecentPickerItem>,
    pub clear_label: String,
}

#[derive(Clone)]
pub struct RecentPickerItem {
    pub id: u64,
    pub label: String,
    pub parent_hint: Option<String>,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
struct TestPickers(HashMap<WindowId, WeakEntity<RecentPicker>>);

#[cfg(any(test, feature = "test-support"))]
impl Global for TestPickers {}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn recent_picker_snapshot(window: &Window, cx: &App) -> Option<RecentPickerSnapshot> {
    if !cx.is_test() {
        return None;
    }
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
    picker: Entity<Picker>,
    items: Option<Vec<RecentPickerItem>>,
    chosen: bool,
    _picker_subscription: Subscription,
    _locale_subscription: Subscription,
}

impl RecentPicker {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        #[cfg(any(test, feature = "test-support"))]
        if cx.is_test() {
            let view = cx.weak_entity();
            let pickers = &mut cx.default_global::<TestPickers>().0;
            pickers.retain(|_, view| view.upgrade().is_some());
            pickers.insert(window.window_handle().window_id(), view);
        }
        let picker = cx.new(|cx| {
            Picker::new(Vec::new(), window, cx)
                .label(t(cx, "yard_shell.recent.title"))
                .empty_message("")
        });
        let picker_subscription = cx.subscribe_in(
            &picker,
            window,
            |this, _, &PickerEvent::Confirmed(index), window, cx| {
                this.confirm(index, window, cx);
            },
        );
        ensure_locale_observer(cx);
        let locale_subscription = cx.observe_global::<LocaleChanged>(Self::refresh_language);
        let entries = recent_documents(cx);
        cx.spawn_in(window, async move |view, cx| {
            let mut entries = entries.await;
            // Fails only when the view or window has gone.
            cx.update(|_, cx| {
                // Fails only when the picker view has gone.
                view.update(cx, |view, cx| {
                    entries.retain(|entry| {
                        shell::document_file_handler(cx, &entry.extension, &entry.path).is_some()
                    });
                    let items = picker_items(&entries);
                    let picker_entries = items
                        .iter()
                        .zip(&entries)
                        .map(|(item, entry)| {
                            let picker_item = PickerItem::new(item.label.clone())
                                .alias(entry.path.to_string_lossy().into_owned());
                            match &item.parent_hint {
                                Some(hint) => picker_item.detail(hint.clone()),
                                None => picker_item,
                            }
                        })
                        .collect();
                    view.items = Some(items);
                    let empty = empty_message(view.items.as_deref(), cx);
                    view.picker.update(cx, |picker, cx| {
                        picker.set_empty_message(empty, cx);
                        picker.set_items(picker_entries, cx);
                    });
                    cx.notify();
                })
                .ok();
            })
            .ok();
        })
        .detach();
        Self {
            picker,
            items: None,
            chosen: false,
            _picker_subscription: picker_subscription,
            _locale_subscription: locale_subscription,
        }
    }

    fn refresh_language(&mut self, cx: &mut Context<Self>) {
        let label = t(cx, "yard_shell.recent.title");
        let empty = empty_message(self.items.as_deref(), cx);
        self.picker.update(cx, |picker, cx| {
            picker.set_label(label, cx);
            picker.set_empty_message(empty, cx);
        });
        cx.notify();
    }

    fn confirm(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.chosen {
            return;
        }
        let Some(item) = self.items.as_ref().and_then(|items| items.get(index)) else {
            return;
        };
        self.chosen = true;
        choose(item.id, window, cx);
    }
}

fn choose(id: u64, window: &mut Window, cx: &mut App) {
    Extension::shell().hide_modal(window, cx);
    open_recent_document(cx, id);
}

impl EventEmitter<DismissEvent> for RecentPicker {}
impl ModalView for RecentPicker {}

impl Focusable for RecentPicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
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
                    .child(self.picker.clone())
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
