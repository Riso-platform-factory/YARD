use super::{UndoBreak, UndoSize, UndoStack};
use crate::{Extension, Redo, Undo, menu_bar::DrawnActionRows, shell::ShellUndoRouting};
use gpui::{
    App, Div, Entity, FocusHandle, Global, InputPreference, InteractiveElement, KeystrokeEvent,
    MenuItem, Subscription, WeakFocusHandle, Window, WindowId,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use yard_ui::{Menu, text_input::is_text_history_target};

#[derive(Clone, Copy)]
enum Command {
    Undo,
    Redo,
}

impl Command {
    fn suffix(self) -> &'static str {
        match self {
            Self::Undo => "undo",
            Self::Redo => "redo",
        }
    }

    fn label<M: Clone + PartialEq + UndoSize>(self, stack: &UndoStack<M>) -> Option<&'static str> {
        match self {
            Self::Undo => stack.undo_label(),
            Self::Redo => stack.redo_label(),
        }
    }
}

type ReadTarget = dyn Fn(Command, &App) -> Option<&'static str>;
type RunCommand = dyn Fn(Command, &mut App);

struct Target {
    focus: WeakFocusHandle,
    namespace: String,
    alive: Box<dyn Fn() -> bool>,
    label: Box<ReadTarget>,
    run: Box<RunCommand>,
}

type WindowTargets = Rc<RefCell<Vec<Rc<Target>>>>;

#[derive(Default)]
struct UndoTargets(HashMap<WindowId, WindowTargets>);

impl Global for UndoTargets {}

impl Extension {
    /// Gives this focus scope the stack's undo and redo commands for this window.
    /// Keep the returned subscription in the view that owns the scope.
    pub fn bind_undo_target<M: Clone + PartialEq + UndoSize + 'static>(
        &self,
        window: &mut Window,
        cx: &mut App,
        focus: &FocusHandle,
        stack: &Entity<UndoStack<M>>,
    ) -> Subscription {
        if !cx.has_global::<UndoTargets>() {
            cx.set_global(ShellUndoRouting { attach });
            cx.set_global(DrawnActionRows(drawn_row));
            cx.intercept_keystrokes(break_group_on_empty_redo).detach();
            cx.on_window_closed(|cx, id| {
                cx.global_mut::<UndoTargets>().0.remove(&id);
            })
            .detach();
        }
        let targets = cx
            .default_global::<UndoTargets>()
            .0
            .entry(window.window_handle().window_id())
            .or_default()
            .clone();
        let observe = window.observe(stack, cx, |_, window, _| window.refresh());
        let release = window.observe_release(stack, cx, |_, window, _| window.refresh());
        let stack = stack.downgrade();
        let on_focus_out = window.on_focus_out(focus, cx, {
            let stack = stack.clone();
            move |_, _, cx| {
                // Fails only when the undo stack view has gone.
                stack
                    .update(cx, |stack, _| stack.break_group(UndoBreak::FocusLeft))
                    .ok();
            }
        });
        let target = Rc::new(Target {
            focus: focus.downgrade(),
            namespace: self.name.clone(),
            alive: Box::new({
                let stack = stack.clone();
                move || stack.is_upgradable()
            }),
            label: Box::new({
                let stack = stack.clone();
                move |command, cx| command.label(stack.upgrade()?.read(cx))
            }),
            run: Box::new(move |command, cx| {
                // Fails only when the undo stack view has gone.
                stack
                    .update(cx, |stack, cx| {
                        let changed = match command {
                            Command::Undo => stack.undo(),
                            Command::Redo => stack.redo(),
                        };
                        if changed {
                            stack.sync(cx);
                            cx.notify();
                        }
                    })
                    .ok();
            }),
        });
        targets.borrow_mut().push(target.clone());
        window.refresh();
        let window = window.to_async(cx);
        let targets = Rc::downgrade(&targets);
        let remove = Subscription::new(move || {
            if let Some(targets) = targets.upgrade() {
                targets
                    .borrow_mut()
                    .retain(|entry| !Rc::ptr_eq(entry, &target));
                window
                    .spawn(async move |window| {
                        // Fails only when the window has gone.
                        window.update(|window, _| window.refresh()).ok();
                    })
                    .detach();
            }
        });
        Subscription::join(
            Subscription::join(remove, observe),
            Subscription::join(release, on_focus_out),
        )
    }
}

fn resolve(focus: &FocusHandle, window: &Window, cx: &App) -> Option<Rc<Target>> {
    if is_text_history_target(focus, window, cx) {
        return None;
    }
    let targets = cx
        .global::<UndoTargets>()
        .0
        .get(&window.window_handle().window_id())?;
    let mut nearest: Option<(Rc<Target>, FocusHandle)> = None;
    for target in targets.borrow().iter() {
        if let Some(scope) = target.focus.upgrade()
            && scope.contains(focus, window)
            && (target.alive)()
            && nearest
                .as_ref()
                .is_none_or(|(_, ancestor)| ancestor.contains(&scope, window))
        {
            nearest = Some((target.clone(), scope));
        }
    }
    nearest.map(|(target, _)| target)
}

fn availability(shell: &FocusHandle, window: &Window, cx: &App) -> [bool; 2] {
    window
        .focused(cx)
        .filter(|focus| shell.contains(focus, window))
        .and_then(|focus| resolve(&focus, window, cx))
        .map_or([false; 2], |target| {
            [Command::Undo, Command::Redo].map(|command| (target.label)(command, cx).is_some())
        })
}

fn attach(root: Div, shell: &FocusHandle, window: &Window, cx: &mut App) -> Div {
    let registered = availability(shell, window, cx);
    let [undo, redo] = registered;
    tracing::trace!(undo, redo, "checked stack action availability");
    // Render reads the previous focus tree. Check again when the drawn tree
    // is committed, even if the focused handle itself has not changed.
    let shell = shell.downgrade();
    window.defer(cx, move |window, cx| {
        if let Some(shell) = shell.upgrade()
            && availability(&shell, window, cx) != registered
        {
            window.refresh();
        }
    });
    let root = if undo {
        root.on_action(|_: &Undo, window, cx| dispatch(Command::Undo, window, cx))
    } else {
        root
    };
    if redo {
        root.on_action(|_: &Redo, window, cx| dispatch(Command::Redo, window, cx))
    } else {
        root
    }
}

fn dispatch(command: Command, window: &mut Window, cx: &mut App) {
    if let Some(target) = window
        .focused(cx)
        .and_then(|focus| resolve(&focus, window, cx))
        .filter(|target| (target.label)(command, cx).is_some())
    {
        (target.run)(command, cx);
    } else {
        cx.propagate();
    }
}

fn break_group_on_empty_redo(event: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    if event.input_preference != InputPreference::KeyBindings {
        return;
    }
    let Some(target) = window
        .focused(cx)
        .and_then(|focus| resolve(&focus, window, cx))
    else {
        return;
    };
    if (target.label)(Command::Redo, cx).is_some() {
        return;
    }
    let mut input = window
        .pending_input_keystrokes()
        .unwrap_or_default()
        .to_vec();
    input.push(event.keystroke.clone());
    let (bindings, pending) = cx
        .key_bindings()
        .borrow()
        .bindings_for_input(&input, &event.context_stack);
    // Observe the winning binding without consuming the keystroke or
    // advertising an action listener for an empty redo branch.
    if !pending
        && bindings
            .first()
            .is_some_and(|binding| binding.action().as_any().is::<Redo>())
    {
        (target.run)(Command::Redo, cx);
    }
}

fn drawn_row(
    menu: Menu,
    item: &MenuItem,
    origin: Option<&FocusHandle>,
    inherited_disabled: bool,
    window: &Window,
    cx: &App,
) -> Menu {
    let MenuItem::Action {
        name,
        action,
        disabled,
        ..
    } = item
    else {
        return menu;
    };
    let command = if action.as_any().is::<Undo>() {
        Command::Undo
    } else {
        Command::Redo
    };
    let disabled = inherited_disabled || *disabled;
    let text = origin.is_some_and(|origin| is_text_history_target(origin, window, cx));
    let target = origin.and_then(|origin| resolve(origin, window, cx));
    let label = target
        .as_ref()
        .and_then(|target| (target.label)(command, cx));
    let enabled = !disabled
        && if text {
            origin.is_some_and(|origin| window.is_action_available_in(action.as_ref(), origin, cx))
        } else {
            label.is_some()
        };
    tracing::trace!(
        text_target = text,
        bound = target.is_some(),
        enabled,
        "checked drawn undo row"
    );

    let Some((origin, target)) = origin.zip(target) else {
        return menu.action_disabled(
            name.clone(),
            action.boxed_clone(),
            origin.cloned(),
            disabled || !text,
        );
    };
    let title = label
        .and_then(|label| {
            yard_i18n::try_t(
                cx,
                &format!("{}.{label}.{}", target.namespace, command.suffix()),
            )
        })
        .unwrap_or_else(|| name.clone());
    let expected = Rc::downgrade(&target);
    let previous = origin.downgrade();
    menu.guarded_action(
        title,
        action.boxed_clone(),
        origin.clone(),
        !enabled,
        move |window, cx| {
            // Menu activation closes the overlay and restores its origin first.
            let target = previous
                .upgrade()
                .filter(|origin| origin.is_focused(window))
                .and_then(|origin| resolve(&origin, window, cx))
                .zip(expected.upgrade())
                .filter(|(target, expected)| Rc::ptr_eq(target, expected))
                .map(|(target, _)| target);
            tracing::trace!(live = target.is_some(), "rechecked drawn undo target");
            if let Some(target) = target.filter(|target| (target.label)(command, cx).is_some()) {
                (target.run)(command, cx);
            }
        },
    )
}
