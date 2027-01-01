#![allow(dead_code)]

use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, PlatformInput, Point,
    VisualTestContext, Window, accesskit::TreeUpdate,
};

#[derive(Default)]
pub struct A11yFrames {
    last: Option<TreeUpdate>,
    frames: Vec<TreeUpdate>,
}

impl A11yFrames {
    pub fn record_update(&mut self, update: Option<&TreeUpdate>) {
        if let Some(update) = update
            && self.last.as_ref() != Some(update)
        {
            let cloned = update.clone();
            self.last = Some(cloned.clone());
            self.frames.push(cloned);
        }
    }

    pub fn record_if_changed(&mut self, window: &Window) {
        self.record_update(window.last_a11y_tree_update());
    }

    pub fn record_drawn(&mut self, window: &Window) {
        if let Some(update) = window.last_a11y_tree_update() {
            let cloned = update.clone();
            self.last = Some(cloned.clone());
            self.frames.push(cloned);
        }
    }

    pub fn record_pending(&mut self, visual: &mut VisualTestContext) {
        visual.update(|window, _| self.record_if_changed(window));
    }

    pub fn set_last(&mut self, tree: &TreeUpdate) {
        self.last = Some(tree.clone());
    }

    pub fn step_executor(&mut self, visual: &mut VisualTestContext) {
        while visual.executor().tick() {
            self.record_pending(visual);
        }
    }

    pub fn click(
        &mut self,
        visual: &mut VisualTestContext,
        position: Point<Pixels>,
        modifiers: Modifiers,
    ) {
        self.record_pending(visual);
        for event in [
            PlatformInput::MouseDown(MouseDownEvent {
                position,
                modifiers,
                button: MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            }),
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                modifiers,
                button: MouseButton::Left,
                click_count: 1,
            }),
        ] {
            visual.update(|window, cx| {
                window.dispatch_event(event, cx);
                self.record_if_changed(window);
            });
            self.step_executor(visual);
        }
    }

    pub fn draw(&mut self, visual: &mut VisualTestContext, count: usize) {
        for _ in 0..count {
            self.record_pending(visual);
            visual.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                window.draw(cx).clear(cx);
                self.record_drawn(window);
            });
            self.step_executor(visual);
        }
    }

    pub fn drain(&mut self) -> Vec<TreeUpdate> {
        std::mem::take(&mut self.frames)
    }
}
