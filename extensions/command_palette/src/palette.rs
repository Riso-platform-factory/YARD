mod matching;
#[cfg(test)]
mod tests;

pub use matching::humanize_action_name;

use gpui::{
    Action, App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Global, InteractiveElement, IntoElement, ParentElement, Render, Role, ScrollStrategy,
    SharedString, StatefulInteractiveElement, Styled, Subscription, UniformListScrollHandle,
    Window, div, rems,
};
use matching::{SearchKeys, rank_commands};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};
use yard_i18n::t;
use yard_shell::Extension;
use yard_ui::ModalSurface;
use yard_ui::{
    Divider, KeyHint, Label, List, ListItem, ListItemSpacing, ModalView, ScrollList, Space,
    TextField, TextInput, TextInputEvent, h_flex, v_flex,
};

gpui::actions!(command_palette, [Toggle]);

mod actions {
    gpui::actions!(command_palette, [SelectNext, SelectPrevious]);
}

const KEY_CONTEXT: &str = "CommandPalette";

#[cfg(target_os = "macos")]
const TOGGLE_KEY: &str = "cmd-shift-p";
#[cfg(not(target_os = "macos"))]
const TOGGLE_KEY: &str = "ctrl-shift-p";

struct LocaleChanged;
impl Global for LocaleChanged {}

/// The extension's init, listed by a composition root.
pub fn init(cx: &mut App, ext: &Extension) {
    for (locale, catalog) in [
        ("en", include_str!("../locales/en.json")),
        ("vi", include_str!("../locales/vi.json")),
    ] {
        // register_strings reports catalog errors and reserved namespaces.
        ext.register_strings(cx, locale, catalog).ok();
    }
    yard_i18n::on_locale_change(cx, |cx| cx.set_global(LocaleChanged));
    ext.bind_keys(
        cx,
        &[
            (TOGGLE_KEY, Box::new(Toggle), "Shell"),
            ("up", Box::new(actions::SelectPrevious), KEY_CONTEXT),
            ("down", Box::new(actions::SelectNext), KEY_CONTEXT),
        ],
    );
    let modal_ext = ext.clone();
    ext.on_action::<Toggle>(cx, move |_, window, cx| {
        let palette_ext = modal_ext.clone();
        modal_ext.toggle_modal(window, cx, move |window, cx| {
            CommandPalette::new(palette_ext, window, cx)
        });
    });
}

struct CommandEntry {
    action: Box<dyn Action>,
    readable: SharedString,
}

fn is_excluded_action(name: &str) -> bool {
    name == Toggle::name_for_type()
        || name == "NoAction"
        || name == "Unbind"
        || name.ends_with("::NoAction")
        || name.ends_with("::Unbind")
}

fn collect_commands(window: &Window, cx: &App) -> Vec<CommandEntry> {
    let mut seen = BTreeSet::new();
    let mut commands = Vec::new();
    for action in window.available_actions(cx) {
        let name = action.name();
        if is_excluded_action(name) || !seen.insert(name.to_owned()) {
            continue;
        }
        let readable = command_label(name, cx);
        commands.push(CommandEntry { action, readable });
    }
    commands
}

fn sort_and_index(commands: &mut [CommandEntry]) -> Vec<SearchKeys> {
    commands.sort_by(|left, right| {
        left.readable
            .as_ref()
            .cmp(right.readable.as_ref())
            .then_with(|| left.action.name().cmp(right.action.name()))
    });
    commands
        .iter()
        .map(|command| SearchKeys::new(&command.readable, command.action.name()))
        .collect()
}

fn command_label(name: &str, cx: &App) -> SharedString {
    if let Some((namespace, action)) = name.rsplit_once("::") {
        let mut snake = String::new();
        let chars: Vec<_> = action.chars().collect();
        for (index, ch) in chars.iter().copied().enumerate() {
            if ch.is_uppercase()
                && index > 0
                && (chars[index - 1].is_lowercase()
                    || chars.get(index + 1).is_some_and(|next| next.is_lowercase()))
            {
                snake.push('_');
            }
            snake.extend(ch.to_lowercase());
        }
        if let Some(label) = yard_i18n::try_t(cx, &format!("{namespace}.action.{snake}")) {
            return label;
        }
    }
    match name {
        "command_palette::SelectNext" => t(cx, "command_palette.select_next"),
        "command_palette::SelectPrevious" => t(cx, "command_palette.select_previous"),
        "yard::FocusNextRegion" => t(cx, "yard_shell.window_bars.focus_next"),
        "yard::FocusPreviousRegion" => t(cx, "yard_shell.window_bars.focus_previous"),
        "yard::ToggleLeftSideBar" => t(cx, "yard_shell.window_bars.toggle_left"),
        "yard::ToggleRightSideBar" => t(cx, "yard_shell.window_bars.toggle_right"),
        "yard::ToggleFullScreen" => t(cx, "command_palette.action.toggle_full_screen"),
        "yard::ToggleAlwaysOnTop" => t(cx, "yard_shell.action.toggle_always_on_top"),
        "yard::ToggleZoom" => t(cx, "command_palette.action.toggle_zoom"),
        "yard::Hide" => t(cx, "command_palette.action.hide"),
        "yard::SelectNextPage" => t(cx, "yard_shell.action.next_page"),
        "yard::SelectPreviousPage" => t(cx, "yard_shell.action.previous_page"),
        "yard::ClosePage" => t(cx, "yard_shell.action.close_page"),
        "yard::CloseTab" => t(cx, "command_palette.action.close_tab"),
        "yard::ReopenClosedTab" => t(cx, "command_palette.action.reopen_closed_tab"),
        "yard::SelectNextTab" => t(cx, "command_palette.action.next_tab"),
        "yard::SelectPreviousTab" => t(cx, "command_palette.action.previous_tab"),
        "yard::SplitLeft" => t(cx, "command_palette.action.split_left"),
        "yard::SplitRight" => t(cx, "command_palette.action.split_right"),
        "yard::SplitUp" => t(cx, "command_palette.action.split_up"),
        "yard::SplitDown" => t(cx, "command_palette.action.split_down"),
        "yard::MoveTabLeft" => t(cx, "command_palette.action.move_tab_left"),
        "yard::MoveTabRight" => t(cx, "command_palette.action.move_tab_right"),
        "yard::MoveTabUp" => t(cx, "command_palette.action.move_tab_up"),
        "yard::MoveTabDown" => t(cx, "command_palette.action.move_tab_down"),
        "yard::GrowPaneWidth" => t(cx, "command_palette.action.grow_pane_width"),
        "yard::ShrinkPaneWidth" => t(cx, "command_palette.action.shrink_pane_width"),
        "yard::GrowPaneHeight" => t(cx, "command_palette.action.grow_pane_height"),
        "yard::ShrinkPaneHeight" => t(cx, "command_palette.action.shrink_pane_height"),
        "yard::ResetPaneSizes" => t(cx, "command_palette.action.reset_pane_sizes"),
        "yard::FocusLeft" => t(cx, "command_palette.action.focus_left"),
        "yard::FocusRight" => t(cx, "command_palette.action.focus_right"),
        "yard::FocusUp" => t(cx, "command_palette.action.focus_up"),
        "yard::FocusDown" => t(cx, "command_palette.action.focus_down"),
        "yard::IncreaseInterfaceSize" => t(cx, "yard_shell.action.increase_interface_size"),
        "yard::DecreaseInterfaceSize" => t(cx, "yard_shell.action.decrease_interface_size"),
        "yard::ResetInterfaceSize" => t(cx, "yard_shell.action.reset_interface_size"),
        "yard::ToggleThemeMode" => t(cx, "yard_shell.action.toggle_theme_mode"),
        "yard::FocusNext" => t(cx, "command_palette.action.focus_next"),
        "yard::FocusPrevious" => t(cx, "command_palette.action.focus_previous"),
        "yard::ShowBackgroundJobs" => t(cx, "yard_shell.background_jobs.command"),
        "yard::FocusToast" => t(cx, "yard_shell.focus_toast"),
        "yard::NewWindow" => t(cx, "command_palette.action.new_window"),
        "yard::OpenRecent" => t(cx, "yard_shell.recent.open"),
        "yard::CopySystemInfo" => t(cx, "yard_shell.system_info.copy"),
        "yard::CopyFrameTiming" => t(cx, "yard_shell.frame_timing.copy"),
        "yard::CloseWindow" => t(cx, "command_palette.action.close_window"),
        "yard::Minimize" => t(cx, "command_palette.action.minimize"),
        "yard::Zoom" => t(cx, "command_palette.action.zoom"),
        "yard::HideApp" => t(cx, "command_palette.action.hide_app"),
        "yard::HideOthers" => t(cx, "command_palette.action.hide_others"),
        "yard::ShowAll" => t(cx, "command_palette.action.show_all"),
        "yard::Dismiss" => t(cx, "command_palette.action.dismiss"),
        "yard::ShowApp" => t(cx, "command_palette.action.show_app"),
        "yard::Quit" => t(cx, "command_palette.action.quit"),
        "settings_editor::Open" => t(cx, "command_palette.action.settings"),
        "text_input::Backspace" => t(cx, "command_palette.text_input.backspace"),
        "text_input::Delete" => t(cx, "command_palette.text_input.delete"),
        "text_input::DeleteWordBackward" => {
            t(cx, "command_palette.text_input.delete_word_backward")
        }
        "text_input::DeleteWordForward" => t(cx, "command_palette.text_input.delete_word_forward"),
        "text_input::DeleteToLineStart" => t(cx, "command_palette.text_input.delete_to_line_start"),
        "text_input::DeleteToLineEnd" => t(cx, "command_palette.text_input.delete_to_line_end"),
        "text_area::DeleteWordForward" => t(cx, "command_palette.text_area.delete_word_forward"),
        "text_area::DeleteToLineStart" => t(cx, "command_palette.text_area.delete_to_line_start"),
        "text_area::DeleteToLineEnd" => t(cx, "command_palette.text_area.delete_to_line_end"),
        "text_input::Left" => t(cx, "command_palette.text_input.left"),
        "text_input::Right" => t(cx, "command_palette.text_input.right"),
        "text_input::WordLeft" => t(cx, "command_palette.text_input.word_left"),
        "text_input::WordRight" => t(cx, "command_palette.text_input.word_right"),
        "text_input::LineStart" => t(cx, "command_palette.text_input.line_start"),
        "text_input::LineEnd" => t(cx, "command_palette.text_input.line_end"),
        "text_input::SelectLeft" => t(cx, "command_palette.text_input.select_left"),
        "text_input::SelectRight" => t(cx, "command_palette.text_input.select_right"),
        "text_input::SelectWordLeft" => t(cx, "command_palette.text_input.select_word_left"),
        "text_input::SelectWordRight" => t(cx, "command_palette.text_input.select_word_right"),
        "text_input::SelectLineStart" => t(cx, "command_palette.text_input.select_line_start"),
        "text_input::SelectLineEnd" => t(cx, "command_palette.text_input.select_line_end"),
        "text_input::SelectAll" => t(cx, "command_palette.text_input.select_all"),
        "text_input::Copy" => t(cx, "command_palette.text_input.copy"),
        "text_input::Cut" => t(cx, "command_palette.text_input.cut"),
        "text_input::Paste" => t(cx, "command_palette.text_input.paste"),
        "yard::Undo" => t(cx, "yard_ui.undo"),
        "yard::Redo" => t(cx, "yard_ui.redo"),
        "text_input::Enter" => t(cx, "command_palette.text_input.enter"),
        _ => humanize_action_name(name).into(),
    }
}

struct CommandPalette {
    ext: Extension,
    previous_focus: Option<FocusHandle>,
    input: Entity<TextInput>,
    commands: Vec<CommandEntry>,
    search_keys: Vec<SearchKeys>,
    matches: Vec<usize>,
    selected: usize,
    accessible_listbox: yard_ui::ListBoxState,
    accessible_options: Vec<(usize, SharedString)>,
    accessible_selected: Option<usize>,
    scroll_handle: UniformListScrollHandle,
    dispatched: bool,
    _input_subscription: Subscription,
    _locale_subscription: Subscription,
}

impl CommandPalette {
    fn new(ext: Extension, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let previous_focus = window.focused(cx);
        let mut commands = collect_commands(window, cx);
        let search_keys = sort_and_index(&mut commands);
        tracing::debug!(count = commands.len(), "commands listed");
        let matches: Vec<usize> = (0..commands.len()).collect();
        let label = t(cx, "command_palette.command");
        let placeholder = t(cx, "command_palette.placeholder");
        let input = cx.new(|cx| {
            TextInput::new(window, cx)
                .label(label)
                .placeholder(placeholder)
        });
        let locale_subscription = cx.observe_global::<LocaleChanged>(Self::refresh_language);
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                |this, input, event, window, cx| match event {
                    TextInputEvent::Changed => {
                        let query = input.read(cx).text().to_owned();
                        this.update_matches(&query, cx);
                    }
                    TextInputEvent::Confirmed => {
                        this.confirm(window, cx);
                    }
                },
            );
        Self {
            ext,
            previous_focus,
            input,
            commands,
            search_keys,
            matches,
            selected: 0,
            accessible_listbox: yard_ui::ListBoxState::default(),
            accessible_options: Vec::new(),
            accessible_selected: None,
            scroll_handle: UniformListScrollHandle::new(),
            dispatched: false,
            _input_subscription: subscription,
            _locale_subscription: locale_subscription,
        }
    }

    fn refresh_language(&mut self, cx: &mut Context<Self>) {
        let label = t(cx, "command_palette.command");
        let placeholder = t(cx, "command_palette.placeholder");
        self.input.update(cx, |input, cx| {
            input.set_label(label, cx);
            input.set_placeholder(placeholder, cx);
        });
        for command in &mut self.commands {
            command.readable = command_label(command.action.name(), cx);
        }
        self.search_keys = sort_and_index(&mut self.commands);
        let query = self.input.read(cx).text().to_owned();
        self.update_matches(&query, cx);
    }

    fn update_matches(&mut self, query: &str, cx: &mut Context<Self>) {
        let names: Vec<&str> = self
            .commands
            .iter()
            .map(|entry| entry.readable.as_ref())
            .collect();
        self.matches = rank_commands(query, &self.search_keys, &names);
        self.selected = 0;
        self.scroll_handle
            .scroll_to_item(0, ScrollStrategy::Nearest);
        tracing::trace!(
            query_length = query.len(),
            count = self.matches.len(),
            "commands matched",
        );
        cx.notify();
    }

    fn select_next(&mut self, _: &actions::SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if self.matches.is_empty() {
            return;
        }
        self.selected = (self.selected + 1) % self.matches.len();
        self.scroll_handle
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn select_previous(
        &mut self,
        _: &actions::SelectPrevious,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.matches.is_empty() {
            return;
        }
        self.selected = self
            .selected
            .checked_sub(1)
            .unwrap_or(self.matches.len() - 1);
        self.scroll_handle
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.matches.is_empty() {
            return;
        }
        self.run_match(self.selected, window, cx);
    }

    fn run_match(&mut self, row_index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.dispatched {
            return;
        }
        let Some(&command_index) = self.matches.get(row_index) else {
            return;
        };
        let action = self.commands[command_index].action.boxed_clone();
        self.dispatched = true;
        let previous_focus = self.previous_focus.clone();
        self.ext.hide_modal(window, cx);
        if let Some(focus) = &previous_focus
            && !focus.contains_focused(window, cx)
        {
            window.focus(focus, cx);
        }
        window.defer(cx, move |window, cx| {
            if let Some(focus) = &previous_focus
                && !focus.contains_focused(window, cx)
            {
                window.focus(focus, cx);
            }
            let entered = Rc::new(RefCell::new(None));
            let entered_in = entered.clone();
            let action_name = SharedString::from(action.name());
            cx.defer(move |_| {
                *entered_in.borrow_mut() = Some(
                    tracing::info_span!("command-run", action = action_name.as_ref()).entered(),
                );
            });
            window.dispatch_action(action, cx);
            cx.defer(move |_| {
                entered.borrow_mut().take();
            });
        });
    }
}

impl EventEmitter<DismissEvent> for CommandPalette {}

impl Focusable for CommandPalette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl ModalView for CommandPalette {}

fn row_content(readable: SharedString, hint: KeyHint) -> gpui::Div {
    h_flex()
        .w_full()
        .py_px()
        .justify_between()
        .gap_2()
        .child(div().min_w_0().truncate().child(Label::new(readable)))
        .child(h_flex().flex_shrink_0().gap_2().child(hint))
}

impl Render for CommandPalette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let options: Vec<_> = self
            .matches
            .iter()
            .map(|&index| (index, self.commands[index].readable.clone()))
            .collect();
        let selected = self.matches.get(self.selected).copied();
        if self.accessible_options != options || self.accessible_selected != selected {
            self.accessible_options.clone_from(&options);
            self.accessible_selected = selected;
            self.input.update(cx, |input, cx| {
                input.set_accessible_listbox(self.accessible_listbox.clone());
                cx.notify();
            });
        }
        self.accessible_listbox.set_options(options, selected);
        let status = self
            .matches
            .is_empty()
            .then(|| t(cx, "command_palette.empty"));
        self.input
            .update(cx, |input, _| input.set_accessible_status(status));
        let count = self.matches.len();
        let body = if count == 0 {
            self.accessible_listbox
                .element(
                    div()
                        .id("command-palette-results")
                        .role(Role::ListBox)
                        .w_full()
                        .child(List::new().empty_message(t(cx, "command_palette.empty"))),
                )
                .into_any_element()
        } else {
            let selected = self.selected;
            let listbox = self.accessible_listbox.clone();
            let previous_focus = self.previous_focus.clone();
            let rows_data: Vec<(usize, SharedString, Box<dyn Action>)> = self
                .matches
                .iter()
                .map(|&command_index| {
                    let entry = &self.commands[command_index];
                    (
                        command_index,
                        entry.readable.clone(),
                        entry.action.boxed_clone(),
                    )
                })
                .collect();
            let palette = cx.weak_entity();
            let rem = window.rem_size();
            let max_height = (window.viewport_size().height - rem * 10.).max(gpui::px(0.)) * 0.95;
            let list_height = (rem * 24.).min(max_height);
            let (_, readable, action) = &rows_data[0];
            let hint = match &previous_focus {
                Some(focus) => KeyHint::for_action_in(action.as_ref(), focus, cx),
                None => KeyHint::for_action(action.as_ref(), cx),
            };
            let row_height = ListItem::new("palette-row-measure")
                .inset(true)
                .spacing(ListItemSpacing::Sparse)
                .child(row_content(readable.clone(), hint))
                .into_any_element()
                .layout_as_root(
                    gpui::size(
                        gpui::AvailableSpace::Definite(rem * 38.),
                        gpui::AvailableSpace::MinContent,
                    ),
                    window,
                    cx,
                )
                .height;
            let height =
                (row_height * count as f32).min((list_height - rem * 0.5).max(gpui::px(0.)));
            self.accessible_listbox
                .element(
                    div()
                        .id("command-palette-results")
                        .role(Role::ListBox)
                        .w_full()
                        .py_1()
                        .child(
                            ScrollList::new(
                                "command-palette-list",
                                count,
                                &self.scroll_handle,
                                move |range, _, cx| {
                                    range
                                        .map(|index| {
                                            let (command_index, readable, action) =
                                                &rows_data[index];
                                            let hint = match &previous_focus {
                                                Some(focus) => KeyHint::for_action_in(
                                                    action.as_ref(),
                                                    focus,
                                                    cx,
                                                ),
                                                None => KeyHint::for_action(action.as_ref(), cx),
                                            };
                                            let palette = palette.clone();
                                            div()
                                                .w_full()
                                                .debug_selector(move || {
                                                    format!("PALETTE-ROW-{index}")
                                                })
                                                .child(
                                                    ListItem::new(("palette-row", *command_index))
                                                        .listbox_option(&listbox, index)
                                                        .aria_label(readable.clone())
                                                        .aria_selected(index == selected)
                                                        .inset(true)
                                                        .spacing(ListItemSpacing::Sparse)
                                                        .on_click(move |window, cx| {
                                                            // Fails only when the palette view is gone.
                                                            palette
                                                                .update(cx, |this, cx| {
                                                                    this.run_match(
                                                                        index, window, cx,
                                                                    );
                                                                })
                                                                .ok();
                                                        })
                                                        .child(row_content(readable.clone(), hint)),
                                                )
                                                .into_any_element()
                                        })
                                        .collect()
                                },
                            )
                            .w_full()
                            .h(height),
                        ),
                )
                .into_any_element()
        };

        div()
            .id("command-palette")
            .role(Role::Dialog)
            .aria_label(t(cx, "command_palette.title"))
            .key_context(KEY_CONTEXT)
            .on_action(|_: &yard_shell::FocusNext, _, _| {})
            .on_action(|_: &yard_shell::FocusPrevious, _, _| {})
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .child(
                ModalSurface::new().w(rems(38.)).overflow_hidden().child(
                    v_flex()
                        .w_full()
                        // Resolve option identities before the input publishes its reference.
                        .with_dynamic_prepaint_order(|_, _| [2, 0, 1].into_iter().collect())
                        .child(
                            h_flex().flex_none().p(Space::S8.rems(cx)).child(
                                TextField::frame(
                                    self.input.focus_handle(cx).is_focused(window),
                                    cx,
                                )
                                .child(self.input.clone()),
                            ),
                        )
                        .child(Divider::horizontal())
                        .child(body),
                ),
            )
    }
}
