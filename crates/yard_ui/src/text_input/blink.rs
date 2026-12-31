use gpui::{Context, FocusHandle, Task, Window};
use std::time::Duration;

pub(crate) const BLINK: Duration = Duration::from_millis(500);

pub(crate) fn has_focus(focus: &FocusHandle, window: &Window) -> bool {
    focus.is_focused(window) && window.is_window_active()
}

#[derive(Default)]
pub(crate) struct Blink {
    hidden: bool,
    timer: Option<Task<()>>,
}

impl Blink {
    pub(crate) fn restart<T: 'static>(&mut self, cx: &Context<T>, get: fn(&mut T) -> &mut Self) {
        self.stop();
        let mut interval = cx.background_executor().timer(BLINK);
        self.timer = Some(cx.spawn(async move |field, cx| {
            loop {
                interval.await;
                let Ok(()) = field.update(cx, |field, cx| {
                    let caret = get(field);
                    if crate::reduced_motion(cx) {
                        caret.hidden = false;
                        return;
                    }
                    caret.hidden = !caret.hidden;
                    tracing::trace!(on = caret.visible(), "caret blink");
                    cx.notify();
                }) else {
                    break;
                };
                interval = cx.background_executor().timer(BLINK);
            }
        }));
    }

    pub(crate) fn stop(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn visible(&self) -> bool {
        !self.hidden
    }

    #[cfg(test)]
    pub(crate) fn running(&self) -> bool {
        self.timer.is_some()
    }
}
