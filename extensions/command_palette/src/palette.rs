use gpui::{
    Action, App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Global, InteractiveElement, IntoElement, ParentElement, Render, Role, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, rems,
};
use std::{
    cell::RefCell,
    cmp::Ordering,
    collections::{BTreeSet, HashMap},
    rc::Rc,
};
use yard_i18n::t;
use yard_keymap::humanize_action_name;
use yard_shell::Extension;
use yard_ui::{KeyHint, ModalSurface, ModalView, Picker, PickerEvent, PickerItem};

gpui::actions!(command_palette, [Toggle]);

#[cfg(target_os = "macos")]
const TOGGLE_KEY: &str = "cmd-shift-p";
#[cfg(not(target_os = "macos"))]
const TOGGLE_KEY: &str = "ctrl-shift-p";

const RECENT_KEY: &str = "recent_commands";
const RECENT_LIMIT: usize = 50;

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
    ext.hide_action::<Toggle>(cx);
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
    name == "NoAction"
        || name == "Unbind"
        || name.ends_with("::NoAction")
        || name.ends_with("::Unbind")
}

fn collect_commands(window: &Window, cx: &App) -> Vec<CommandEntry> {
    let mut seen = BTreeSet::new();
    let mut commands = Vec::new();
    for action in window.available_actions(cx) {
        let name = action.name();
        if is_excluded_action(name)
            || yard_ui::is_action_hidden(cx, name)
            || !seen.insert(name.to_owned())
        {
            continue;
        }
        let readable = action_label(name, cx);
        commands.push(CommandEntry { action, readable });
    }
    commands
}

fn parse_recent(value: serde_json::Value) -> Option<Vec<String>> {
    let serde_json::Value::Array(items) = value else {
        return None;
    };
    items
        .into_iter()
        .map(|item| match item {
            serde_json::Value::String(name) => Some(name),
            _ => None,
        })
        .collect()
}

fn read_recent(ext: &Extension, cx: &mut App, warn: bool) -> Vec<String> {
    let Some(value) = ext.stored(cx, RECENT_KEY) else {
        return Vec::new();
    };
    match parse_recent(value) {
        Some(recent) => recent,
        None => {
            if warn {
                tracing::warn!("recent commands store value is not an array of strings");
                log::warn!("recent commands store value is not an array of strings");
            }
            Vec::new()
        }
    }
}

fn record_recent(ext: &Extension, action: &str, cx: &mut App) {
    let mut recent = read_recent(ext, cx, false);
    recent.retain(|name| name != action);
    recent.insert(0, action.to_owned());
    recent.truncate(RECENT_LIMIT);
    let count = recent.len();
    let value =
        serde_json::Value::Array(recent.into_iter().map(serde_json::Value::String).collect());
    ext.store(cx, RECENT_KEY, value);
    tracing::debug!(count, "recent commands stored");
}

fn picker_items(commands: &mut [CommandEntry], recent: &[String]) -> Vec<PickerItem> {
    let mut positions = HashMap::with_capacity(recent.len());
    for (index, name) in recent.iter().enumerate() {
        positions.entry(name.as_str()).or_insert(index);
    }
    commands.sort_by(|left, right| {
        match (
            positions.get(left.action.name()),
            positions.get(right.action.name()),
        ) {
            (Some(l), Some(r)) => l.cmp(r),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => left
                .readable
                .as_ref()
                .cmp(right.readable.as_ref())
                .then_with(|| left.action.name().cmp(right.action.name())),
        }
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

fn action_label(name: &str, cx: &App) -> SharedString {
    yard_ui::action_label(cx, name).unwrap_or_else(|| humanize_action_name(name).into())
}

struct CommandPalette {
    ext: Extension,
    previous_focus: Option<FocusHandle>,
    picker: Entity<Picker>,
    commands: Vec<CommandEntry>,
    recent: Vec<String>,
    dispatched: bool,
    _picker_subscription: Subscription,
    _locale_subscription: Subscription,
}

impl CommandPalette {
    fn new(ext: Extension, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let previous_focus = window.focused(cx);
        let mut commands = collect_commands(window, cx);
        let recent = read_recent(&ext, cx, true);
        let items = picker_items(&mut commands, &recent);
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
            recent,
            dispatched: false,
            _picker_subscription: subscription,
            _locale_subscription: locale_subscription,
        }
    }

    fn refresh_language(&mut self, cx: &mut Context<Self>) {
        for command in &mut self.commands {
            command.readable = action_label(command.action.name(), cx);
        }
        let items = picker_items(&mut self.commands, &self.recent);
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
        let ext = self.ext.clone();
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
            cx.defer(move |cx| {
                *entered_in.borrow_mut() = Some(
                    tracing::info_span!("command-run", action = action_name.as_ref()).entered(),
                );
                record_recent(&ext, action_name.as_ref(), cx);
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
