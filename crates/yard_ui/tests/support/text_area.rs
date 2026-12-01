use gpui::{
    AppContext, Bounds, ClipboardItem, Context, Entity, EntityInputHandler, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyBinding, Keystroke, ParentElement, Pixels, Point, Render,
    ScrollDelta, ScrollEvent, ScrollHandle, StatefulInteractiveElement, Styled, TestAppContext,
    VisualTestContext, Window, canvas, div, point, px, size,
};
use std::{cell::Cell, ops::Range, rc::Rc};
use yard_ui::{TextArea, TextInputEvent, bind_text_area_keys, v_flex};

pub const RAW: &str = "a\r\nb\rc\u{85}d\u{2028}e\u{2029}f\tg";
pub const NORMALIZED: &str = "a\nb\nc\nd\ne\nf    g";

#[cfg(target_os = "macos")]
pub const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
pub const PRIMARY: &str = "ctrl";
#[cfg(target_os = "macos")]
pub const WORD: &str = "alt";
#[cfg(not(target_os = "macos"))]
pub const WORD: &str = "ctrl";

pub fn shortcut(key: &str) -> String {
    format!("{PRIMARY}-{key}")
}

gpui::actions!(text_area_acceptance, [NextField, PreviousField]);

pub struct Host {
    pub area: Entity<TextArea>,
    pub before: FocusHandle,
    pub after: FocusHandle,
    pub width: Pixels,
    pub max_height: Option<Pixels>,
    pub scroll_parent: Option<(Pixels, ScrollHandle)>,
    pub replace_during_paint: Option<String>,
    wheel_events: Rc<Cell<usize>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let wheel_events = self.wheel_events.clone();
        let replacement = self.replace_during_paint.take().map(|text| {
            let area = self.area.clone();
            canvas(
                |_, _, _| (),
                move |_, (), _, cx| area.update(cx, |area, cx| area.set_text(text, cx)),
            )
        });
        let area = div().w(self.width).child(self.area.clone());
        let area = match (&self.scroll_parent, self.max_height) {
            (Some((height, scroll)), _) => div()
                .id("text-area-test-scroll-parent")
                .debug_selector(|| "text-area-test-scroll-parent".into())
                .w(self.width)
                .h(*height)
                .overflow_y_scroll()
                .track_scroll(scroll)
                .child(area)
                .into_any_element(),
            (None, Some(height)) => area.h(height).overflow_hidden().into_any_element(),
            (None, None) => area.into_any_element(),
        };
        v_flex()
            .size_full()
            .key_context("TextAreaTestHost")
            .on_action(|_: &NextField, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousField, window, cx| window.focus_prev(cx))
            .on_scroll(move |_, _, _| wheel_events.set(wheel_events.get() + 1))
            .child(div().id("before").track_focus(&self.before).h(px(24.)))
            .child(area)
            .child(div().id("after").track_focus(&self.after).h(px(24.)))
            .children(replacement)
    }
}

pub struct Fixture {
    pub host: Entity<Host>,
    pub area: Entity<TextArea>,
    pub cx: VisualTestContext,
    pub changed: Rc<Cell<usize>>,
    pub confirmed: Rc<Cell<usize>>,
    pub parent_wheels: Rc<Cell<usize>>,
}

impl Fixture {
    pub fn new(cx: &mut TestAppContext, width: f32, rows: Option<usize>, read_only: bool) -> Self {
        Self::with_label(cx, width, rows, read_only, Some("Notes"))
    }

    pub fn with_label(
        cx: &mut TestAppContext,
        width: f32,
        rows: Option<usize>,
        read_only: bool,
        label: Option<&'static str>,
    ) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_area_keys(cx);
            cx.bind_keys([
                KeyBinding::new("tab", NextField, Some("TextAreaTestHost")),
                KeyBinding::new("shift-tab", PreviousField, Some("TextAreaTestHost")),
            ]);
        });
        let parent_wheels = Rc::new(Cell::new(0));
        let wheel_events = parent_wheels.clone();
        let window = cx.open_window(size(px(640.), px(480.)), move |window, cx| Host {
            area: cx.new(|cx| {
                let area = TextArea::new(window, cx)
                    .placeholder("Write something…")
                    .read_only(read_only);
                let area = match label {
                    Some(label) => area.label(label),
                    None => area,
                };
                match rows {
                    Some(rows) => area.rows(rows),
                    None => area,
                }
            }),
            before: cx.focus_handle().tab_stop(true),
            after: cx.focus_handle().tab_stop(true),
            width: px(width),
            max_height: None,
            scroll_parent: None,
            replace_during_paint: None,
            wheel_events,
        });
        let host = window.root(cx).expect("fixture window has a root");
        let area = host.read_with(cx, |host, _| host.area.clone());
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let changed = Rc::new(Cell::new(0));
        let confirmed = Rc::new(Cell::new(0));
        let (changes, confirmations) = (changed.clone(), confirmed.clone());
        cx.update(|window, cx| {
            cx.subscribe(&area, move |_, event, _| match event {
                TextInputEvent::Changed => changes.set(changes.get() + 1),
                TextInputEvent::Confirmed => confirmations.set(confirmations.get() + 1),
            })
            .detach();
            window.activate_window();
            area.focus_handle(cx).focus(window, cx);
        });
        let mut fixture = Self {
            host,
            area,
            cx,
            changed,
            confirmed,
            parent_wheels,
        };
        fixture.draw();
        fixture
    }

    pub fn draw(&mut self) {
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.cx.run_until_parked();
    }

    pub fn viewport(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("yard-text-area-viewport")
            .expect("the TextArea viewport was drawn")
    }

    pub fn read<T>(&mut self, read: impl FnOnce(&TextArea) -> T) -> T {
        self.area.read_with(&self.cx, |area, _| read(area))
    }

    pub fn update<T>(
        &mut self,
        update: impl FnOnce(&mut TextArea, &mut Window, &mut Context<TextArea>) -> T,
    ) -> T {
        self.cx
            .update(|window, cx| self.area.update(cx, |area, cx| update(area, window, cx)))
    }

    pub fn text(&mut self) -> String {
        self.read(|area| area.text().to_owned())
    }

    pub fn set_text(&mut self, text: &str) {
        self.update(|area, _, cx| area.set_text(text, cx));
        self.draw();
    }

    pub fn caret(&mut self) -> usize {
        self.read(|area| area.caret().0)
    }

    pub fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
    }

    pub fn shortcut(&mut self, key: &str) {
        self.keys(&shortcut(key));
    }

    pub fn type_chunk(&mut self, text: &str) {
        // A platform can deliver multiple characters in one text-input event.
        // Preserve the raw string here, including the CRLF pair and the tab.
        self.cx.update(|window, cx| {
            window.dispatch_keystroke(
                Keystroke {
                    key: "a".into(),
                    key_char: Some(text.into()),
                    ..Keystroke::default()
                },
                cx,
            );
        });
        self.cx.run_until_parked();
    }

    pub fn paste(&mut self, text: &str) {
        self.cx
            .write_to_clipboard(ClipboardItem::new_string(text.into()));
        self.shortcut("v");
    }

    pub fn clipboard(&self) -> Option<String> {
        self.cx.read_from_clipboard().and_then(|item| item.text())
    }

    pub fn mark(&mut self, text: &str) {
        let at = text.encode_utf16().count();
        self.update(|area, window, cx| {
            area.replace_and_mark_text_in_range(None, text, Some(at..at), window, cx);
        });
    }

    pub fn commit(&mut self, text: &str) {
        self.update(|area, window, cx| area.replace_text_in_range(None, text, window, cx));
    }

    pub fn bounds(&mut self, range: Range<usize>) -> Bounds<Pixels> {
        let viewport = self.viewport();
        self.update(|area, window, cx| area.bounds_for_range(range, viewport, window, cx))
            .expect("the TextArea reports bounds for the requested UTF-16 range")
    }

    pub fn fragments(&mut self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let viewport = self.viewport();
        self.update(|area, window, cx| area.selection_bounds_for_range(range, viewport, window, cx))
    }

    pub fn index_at(&mut self, point: Point<Pixels>) -> Option<usize> {
        self.update(|area, window, cx| area.character_index_for_point(point, window, cx))
    }

    pub fn wheel(&mut self, delta_y: f32) {
        let position = self.viewport().center();
        self.wheel_at(position, delta_y);
    }

    pub fn wheel_at(&mut self, position: Point<Pixels>, delta_y: f32) {
        self.cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(delta_y))),
            ..ScrollEvent::default()
        });
        self.draw();
    }
}
