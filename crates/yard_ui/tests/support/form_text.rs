use gpui::{
    AppContext, ClipboardItem, Context, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, KeyBinding, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, px, size,
};
use std::{cell::RefCell, ops::Range, rc::Rc};
use yard_ui::{TextInput, TextInputEvent, bind_text_input_keys, v_flex};

pub const PRIMARY: &str = if cfg!(target_os = "macos") {
    "cmd"
} else {
    "ctrl"
};
pub const WORD: &str = if cfg!(target_os = "macos") {
    "alt"
} else {
    "ctrl"
};
gpui::actions!(form_text_tests, [NextField]);

struct Host<E> {
    editor: Entity<E>,
    before: FocusHandle,
    after: FocusHandle,
}

impl<E: Render> Render for Host<E> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
        v_flex()
            .size_full()
            .p_4()
            .key_context("FormTextTest")
            .on_action(|_: &NextField, window, cx| window.focus_next(cx))
            .child(
                div()
                    .id("before-form-input")
                    .track_focus(&self.before)
                    .h(px(20.)),
            )
            .child(
                div()
                    .w(px(320.))
                    .debug_selector(|| "form-editor".into())
                    .child(self.editor.clone()),
            )
            .child(
                div()
                    .id("after-form-input")
                    .track_focus(&self.after)
                    .h(px(20.)),
            )
    }
}

pub struct Editor<E> {
    pub view: VisualTestContext,
    pub entity: Entity<E>,
    pub before: FocusHandle,
    pub after: FocusHandle,
    events: Rc<RefCell<Vec<&'static str>>>,
}

impl<E: Render + EventEmitter<TextInputEvent>> Editor<E> {
    pub fn open(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Window, &mut Context<E>) -> E,
    ) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
            cx.bind_keys([KeyBinding::new("tab", NextField, Some("FormTextTest"))]);
        });
        let window = cx.open_window(size(px(500.), px(300.)), |window, cx| Host {
            editor: cx.new(|cx| build(window, cx)),
            before: cx.focus_handle().tab_stop(true),
            after: cx.focus_handle().tab_stop(true),
        });
        let (entity, before, after) = window
            .read_with(cx, |host, _| {
                (host.editor.clone(), host.before.clone(), host.after.clone())
            })
            .unwrap();
        let mut view = VisualTestContext::from_window(window.into(), cx);
        let events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        view.update(|window, cx| {
            cx.subscribe(&entity, move |_, event: &TextInputEvent, _| {
                seen.borrow_mut().push(match event {
                    TextInputEvent::Changed => "changed",
                    TextInputEvent::Confirmed => "confirmed",
                });
            })
            .detach();
            window.activate_window();
            before.focus(window, cx);
        });
        let mut editor = Self {
            view,
            entity,
            before,
            after,
            events,
        };
        editor.draw();
        editor
    }

    pub fn update<T>(
        &mut self,
        update: impl FnOnce(&mut E, &mut Window, &mut Context<E>) -> T,
    ) -> T {
        self.view.update(|window, cx| {
            self.entity
                .update(cx, |editor, cx| update(editor, window, cx))
        })
    }

    pub fn read<T>(&self, read: impl FnOnce(&E) -> T) -> T {
        self.entity.read_with(&self.view, |editor, _| read(editor))
    }

    pub fn draw(&mut self) {
        self.view.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.view.run_until_parked();
    }

    pub fn keys(&mut self, keys: &str) {
        self.view.simulate_keystrokes(keys);
    }

    pub fn shortcut(&mut self, key: &str) {
        self.keys(&format!("{PRIMARY}-{key}"));
    }

    pub fn clipboard(&self) -> Option<String> {
        self.view.read_from_clipboard().and_then(|item| item.text())
    }

    pub fn write_clipboard(&self, value: &str) {
        self.view
            .write_to_clipboard(ClipboardItem::new_string(value.to_owned()));
    }

    pub fn paste(&mut self, value: &str) {
        self.write_clipboard(value);
        self.shortcut("v");
    }

    pub fn events(&self) -> Vec<&'static str> {
        self.events.borrow().clone()
    }
}

impl Editor<TextInput> {
    pub fn focus(&mut self) {
        self.view
            .update(|window, cx| self.entity.focus_handle(cx).focus(window, cx));
        self.draw();
    }

    pub fn text(&self) -> String {
        self.read(|input| input.text().to_owned())
    }

    pub fn set_text(&mut self, text: &str) {
        self.update(|input, _, cx| input.set_text(text, cx));
        self.draw();
    }

    pub fn selection(&mut self) -> Range<usize> {
        self.update(|input, window, cx| input.selected_text_range(true, window, cx).unwrap().range)
    }

    pub fn ime_mark(&mut self, text: &str) {
        self.update(|input, window, cx| {
            input.replace_and_mark_text_in_range(None, text, None, window, cx)
        });
    }

    pub fn ime_commit(&mut self, text: &str) {
        self.update(|input, window, cx| input.replace_text_in_range(None, text, window, cx));
    }
}
