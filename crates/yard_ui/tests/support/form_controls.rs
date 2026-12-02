use gpui::{
    AnyElement, Bounds, Context, FocusHandle, InteractiveElement, IntoElement, KeyBinding,
    KeyUpEvent, Keystroke, Modifiers, ParentElement, Pixels, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, px, size,
};

gpui::actions!(form_control_tests, [NextField, PreviousField]);

struct Host<F> {
    control: F,
    before: FocusHandle,
    after: FocusHandle,
}

impl<F: Fn() -> AnyElement + 'static> Render for Host<F> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        yard_ui::v_flex()
            .size_full()
            .items_start()
            .gap_3()
            .p_4()
            .key_context("FormControlTests")
            .on_action(|_: &NextField, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousField, window, cx| window.focus_prev(cx))
            .child(div().id("form-before").track_focus(&self.before).h(px(20.)))
            .child((self.control)())
            .child(div().id("form-after").track_focus(&self.after).h(px(20.)))
    }
}

pub struct Form {
    pub visual: VisualTestContext,
    pub before: FocusHandle,
    pub after: FocusHandle,
}

impl Form {
    pub fn open(cx: &mut TestAppContext, control: impl Fn() -> AnyElement + 'static) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            cx.bind_keys([
                KeyBinding::new("tab", NextField, Some("FormControlTests")),
                KeyBinding::new("shift-tab", PreviousField, Some("FormControlTests")),
            ]);
        });
        let window = cx.open_window(size(px(640.), px(480.)), |_, cx| Host {
            control,
            before: cx.focus_handle().tab_stop(true),
            after: cx.focus_handle().tab_stop(true),
        });
        let (before, after) = window
            .read_with(cx, |host, _| (host.before.clone(), host.after.clone()))
            .unwrap();
        let mut form = Self {
            visual: VisualTestContext::from_window(window.into(), cx),
            before,
            after,
        };
        form.visual.update(|window, cx| {
            window.activate_window();
            window.focus(&form.before, cx);
        });
        form.draw();
        form
    }

    pub fn draw(&mut self) {
        self.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    pub fn key(&mut self, key: &str) {
        // Match yard_test::press_key, including key-up for GPUI click activation.
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(KeyUpEvent { keystroke });
        self.draw();
    }

    pub fn focused(&mut self) -> Option<FocusHandle> {
        self.visual.update(|window, cx| window.focused(cx))
    }

    pub fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} was not drawn"))
    }

    pub fn click(&mut self, selector: &'static str) {
        let at = self.bounds(selector).center();
        self.visual.simulate_click(at, Modifiers::default());
        self.draw();
    }

    pub fn ring(&mut self, selector: &'static str) -> bool {
        let bounds = self.bounds(selector).dilate(px(4.));
        self.visual.update(|window, cx| {
            let color = yard_ui::palette(cx).border_focused;
            let scale = window.scale_factor();
            window.painted_quads().iter().any(|quad| {
                quad.border_color == color
                    && quad.border_widths.top.as_f32() > 0.
                    && bounds.contains(&quad.bounds.origin.map(|value| px(value.as_f32() / scale)))
                    && bounds.contains(
                        &quad
                            .bounds
                            .bottom_right()
                            .map(|value| px(value.as_f32() / scale)),
                    )
            })
        })
    }
}
