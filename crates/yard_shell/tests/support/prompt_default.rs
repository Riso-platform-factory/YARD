//! Records the exact buttons supplied to GPUI's public prompt-builder seam.
//! GPUI's TestPlatform exposes pending text, but not pending button order.
#![allow(dead_code)]

use gpui::{AppContext, EventEmitter, Focusable, IntoElement, TestAppContext};
use std::{cell::RefCell, rc::Rc};
use yard_shell::{Extension, Prompt, Shell};

#[derive(Default)]
pub struct Recording {
    pub shown: Vec<Vec<gpui::PromptButton>>,
    pub view: Option<gpui::Entity<RecordedPrompt>>,
}

pub struct RecordedPrompt(gpui::FocusHandle);
impl EventEmitter<gpui::PromptResponse> for RecordedPrompt {}
impl Focusable for RecordedPrompt {
    fn focus_handle(&self, _: &gpui::App) -> gpui::FocusHandle {
        self.0.clone()
    }
}
impl gpui::Render for RecordedPrompt {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
    }
}

pub fn record(cx: &TestAppContext) -> Rc<RefCell<Recording>> {
    let recording = Rc::new(RefCell::new(Recording::default()));
    let output = recording.clone();
    cx.update(move |cx| {
        cx.set_prompt_builder(move |_, _, _, buttons, handle, window, cx| {
            let view = cx.new(|cx| RecordedPrompt(cx.focus_handle()));
            output.borrow_mut().shown.push(buttons.to_vec());
            output.borrow_mut().view = Some(view.clone());
            handle.with_view(view, window, cx)
        });
    });
    recording
}

pub fn choose(recording: &Rc<RefCell<Recording>>, position: usize, cx: &mut TestAppContext) {
    let view = recording.borrow_mut().view.take().expect("a shown prompt");
    view.update(cx, |_, cx| cx.emit(gpui::PromptResponse(position)));
    cx.run_until_parked();
}

pub fn setup(cx: &mut TestAppContext) -> (Extension, gpui::WindowHandle<Shell>) {
    cx.update(yard_ui::init);
    let ext = cx.update(|cx| {
        yard_shell::bind_default_keys(cx);
        Extension::new(cx, "default-test").unwrap()
    });
    let window = {
        let __yard_open = cx.update(|cx| cx.open_window(Default::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), gpui::size(gpui::px(800.), gpui::px(600.)));
    draw(window, cx);
    (ext, window)
}

pub fn draw(window: gpui::WindowHandle<Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
}

pub fn ask(
    ext: &Extension,
    window: gpui::WindowHandle<Shell>,
    cx: &mut TestAppContext,
    prompt: Prompt,
) -> Rc<RefCell<Vec<Option<usize>>>> {
    let answers = Rc::new(RefCell::new(Vec::new()));
    let output = answers.clone();
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.prompt(prompt, window, cx, move |answer, _| {
                output.borrow_mut().push(answer)
            });
        })
        .unwrap();
    answers
}
