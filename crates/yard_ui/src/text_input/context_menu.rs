use crate::{TextArea, TextInput};
use gpui::{
    Action, App, Bounds, Context, Div, Entity, FocusHandle, Global, MouseDownEvent, Pixels, Point,
    Stateful, WeakEntity, Window,
};
use std::{any::Any, cell::RefCell, rc::Rc};

type Prepare<E> =
    fn(&mut E, Option<Point<Pixels>>, &mut Window, &mut Context<E>) -> Option<PreparedMenu>;

#[derive(Clone, Default)]
pub(crate) struct Options(pub Rc<RefCell<Configuration>>);

pub(crate) struct Configuration {
    pub enabled: bool,
    pub extensions: Vec<Rc<dyn Any>>,
}

impl Default for Configuration {
    fn default() -> Self {
        Self {
            enabled: true,
            extensions: Vec::new(),
        }
    }
}

impl Options {
    pub(crate) fn control_click(&self, event: &MouseDownEvent, cx: &App) -> bool {
        self.0.borrow().enabled
            && cfg!(target_os = "macos")
            && event.modifiers.control
            && cx.has_global::<Provider>()
    }
}

pub(crate) trait Editor {
    fn options(&self) -> &Options;
    fn actions() -> [Box<dyn Action>; 6];
}

macro_rules! text_actions {
    ($editor:ty, $($module:ident)::+) => {
        impl Editor for $editor {
            fn options(&self) -> &Options {
                &self.menu
            }

            fn actions() -> [Box<dyn Action>; 6] {
                use crate::$($module)::+::{Copy, Cut, Paste, Redo, SelectAll, Undo};
                [
                    Box::new(Undo),
                    Box::new(Redo),
                    Box::new(Cut),
                    Box::new(Copy),
                    Box::new(Paste),
                    Box::new(SelectAll),
                ]
            }
        }
    };
}

text_actions!(TextInput, text_input);
text_actions!(TextArea, text_area::actions);

#[allow(dead_code, reason = "Read by the dev text-menu provider")]
pub(crate) struct PreparedMenu {
    pub focus: FocusHandle,
    pub enabled: [bool; 6],
    pub anchor: Option<Bounds<Pixels>>,
}

#[allow(dead_code, reason = "Read by the dev text-menu provider")]
pub(crate) struct EditorMenu {
    pub prepared: PreparedMenu,
    pub actions: [Box<dyn Action>; 6],
    pub extensions: Vec<Rc<dyn Any>>,
}

pub(crate) type BuildMenu =
    Box<dyn Fn(Option<Point<Pixels>>, &mut Window, &mut App) -> Option<EditorMenu>>;
type AttachMenu = fn(Stateful<Div>, bool, BuildMenu) -> Stateful<Div>;
type FocusedMenu = fn(&FocusHandle, &Window, &App) -> Option<[FocusHandle; 2]>;

pub(crate) struct Provider {
    pub attach: AttachMenu,
    pub focused: FocusedMenu,
}
impl Global for Provider {}

pub(crate) fn editor_menu<E: Editor + 'static>(
    element: Stateful<Div>,
    editor: WeakEntity<E>,
    options: &Options,
    prepare: Prepare<E>,
    cx: &App,
) -> Stateful<Div> {
    if let Some(provider) = cx
        .try_global::<Provider>()
        .filter(|_| options.0.borrow().enabled)
    {
        (provider.attach)(element, true, builder(editor, prepare))
    } else {
        element
    }
}

pub(crate) fn field_padding(
    element: Stateful<Div>,
    input: &Entity<TextInput>,
    options: &Options,
    cx: &App,
) -> Stateful<Div> {
    let editor = input.read(cx);
    if let Some(provider) = cx
        .try_global::<Provider>()
        .filter(|_| options.0.borrow().enabled && !editor.is_disabled())
    {
        (provider.attach)(
            element,
            false,
            builder(input.downgrade(), TextInput::prepare_padding_menu),
        )
    } else {
        element
    }
}

fn builder<E: Editor + 'static>(editor: WeakEntity<E>, prepare: Prepare<E>) -> BuildMenu {
    Box::new(move |position, window, cx| {
        editor
            .update(cx, |editor, cx| {
                Some(EditorMenu {
                    prepared: prepare(editor, position, window, cx)?,
                    actions: E::actions(),
                    extensions: editor.options().0.borrow().extensions.clone(),
                })
            })
            .ok()?
    })
}

pub(crate) fn focused_menu(
    origin: &FocusHandle,
    window: &Window,
    cx: &App,
) -> Option<[FocusHandle; 2]> {
    (cx.try_global::<Provider>()?.focused)(origin, window, cx)
}
