#[cfg(test)]
mod tests;

use gpui::{
    Action, App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Global, InteractiveElement, IntoElement, ParentElement, Render, Role, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, rems,
};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc};
use yard_i18n::t;
use yard_shell::Extension;
use yard_ui::{KeyHint, ModalSurface, ModalView, Picker, PickerEvent, PickerItem};

gpui::actions!(command_palette, [Toggle]);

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
    ext.bind_keys(cx, &[(TOGGLE_KEY, Box::new(Toggle), "Shell")]);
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

fn picker_items(commands: &mut [CommandEntry]) -> Vec<PickerItem> {
    commands.sort_by(|left, right| {
        left.readable
            .as_ref()
            .cmp(right.readable.as_ref())
            .then_with(|| left.action.name().cmp(right.action.name()))
    });
    commands
        .iter()
        .map(|command| {
            let item = PickerItem::new(command.readable.clone());
            let english = humanize_action_name(command.action.name());
            if english == command.readable.as_str() {
                item
            } else {
                item.alias(english)
            }
        })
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

/// Turns a GPUI action name such as `yard::ToggleZoom` into its readable
/// palette label, such as `yard: toggle zoom`.
pub fn humanize_action_name(name: &str) -> String {
    let mut parts = Vec::new();
    for segment in name.split("::") {
        let mut words = Vec::new();
        for piece in segment.split('_').filter(|piece| !piece.is_empty()) {
            words.push(split_camel_words(piece));
        }
        parts.push(words.join(" "));
    }
    parts.join(": ")
}

fn split_camel_words(piece: &str) -> String {
    let chars: Vec<char> = piece.chars().collect();
    let mut out = String::with_capacity(piece.len() + 4);
    for (index, &ch) in chars.iter().enumerate() {
        if ch.is_uppercase() {
            let prev_upper = index > 0 && chars[index - 1].is_uppercase();
            let next_lower = chars.get(index + 1).is_some_and(|next| next.is_lowercase());
            let next_upper = chars.get(index + 1).is_some_and(|next| next.is_uppercase());
            if index > 0 && (!prev_upper || next_lower) {
                out.push(' ');
            }
            if next_upper || (prev_upper && !next_lower) {
                out.push(ch);
            } else {
                out.extend(ch.to_lowercase());
            }
        } else {
            out.push(ch);
        }
    }
    out
}

struct CommandPalette {
    ext: Extension,
    previous_focus: Option<FocusHandle>,
    picker: Entity<Picker>,
    commands: Vec<CommandEntry>,
    dispatched: bool,
    _picker_subscription: Subscription,
    _locale_subscription: Subscription,
}

impl CommandPalette {
    fn new(ext: Extension, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let previous_focus = window.focused(cx);
        let mut commands = collect_commands(window, cx);
        let items = picker_items(&mut commands);
        tracing::debug!(count = commands.len(), "commands listed");
        let palette = cx.weak_entity();
        let picker = cx.new(|cx| {
            Picker::new(items, window, cx)
                .label(t(cx, "command_palette.command"))
                .placeholder(t(cx, "command_palette.placeholder"))
                .empty_message(t(cx, "command_palette.empty"))
                .trailing(move |index, _, cx| {
                    let Some(palette) = palette.upgrade() else {
                        return gpui::Empty.into_any_element();
                    };
                    let palette = palette.read(cx);
                    let action = palette.commands[index].action.as_ref();
                    match &palette.previous_focus {
                        Some(focus) => KeyHint::for_action_in(action, focus, cx),
                        None => KeyHint::for_action(action, cx),
                    }
                    .into_any_element()
                })
        });
        let locale_subscription = cx.observe_global::<LocaleChanged>(Self::refresh_language);
        let subscription = cx.subscribe_in(
            &picker,
            window,
            |this, _, &PickerEvent::Confirmed(index), window, cx| {
                this.run_match(index, window, cx);
            },
        );
        Self {
            ext,
            previous_focus,
            picker,
            commands,
            dispatched: false,
            _picker_subscription: subscription,
            _locale_subscription: locale_subscription,
        }
    }

    fn refresh_language(&mut self, cx: &mut Context<Self>) {
        for command in &mut self.commands {
            command.readable = command_label(command.action.name(), cx);
        }
        let items = picker_items(&mut self.commands);
        self.picker.update(cx, |picker, cx| {
            picker.set_label(t(cx, "command_palette.command"), cx);
            picker.set_placeholder(t(cx, "command_palette.placeholder"), cx);
            picker.set_empty_message(t(cx, "command_palette.empty"), cx);
            picker.set_items(items, cx);
        });
        cx.notify();
    }

    fn run_match(&mut self, command_index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.dispatched {
            return;
        }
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
        self.picker.focus_handle(cx)
    }
}

impl ModalView for CommandPalette {}

impl Render for CommandPalette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("command-palette")
            .role(Role::Dialog)
            .aria_label(t(cx, "command_palette.title"))
            .on_action(|_: &yard_shell::FocusNext, _, _| {})
            .on_action(|_: &yard_shell::FocusPrevious, _, _| {})
            .child(
                ModalSurface::new()
                    .w(rems(38.))
                    .overflow_hidden()
                    .child(self.picker.clone()),
            )
    }
}
