use gpui::{App, AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Window};
use yard_shell::Extension;
use yard_ui::{
    Button, Label, TextColor, TextInput, Toast, ToastKind, active_theme, color, high_contrast,
    v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    if std::env::var("A11Y_PREFS_TOUR").as_deref() != Ok("on") {
        return;
    }
    let _group = tracing::info_span!("a11y-prefs-tour-init").entered();
    let ext_for_view = ext.clone();
    ext.register(cx, "a11y_prefs_tour.page", &[], move |_, _, window, cx| {
        cx.new(|cx| Page {
            ext: ext_for_view.clone(),
            input: cx.new(|cx| TextInput::new(window, cx).placeholder("Placeholder text")),
        })
        .into()
    });
    ext.place_root(cx, "a11y-prefs-tour", "a11y_prefs_tour.page");
    tracing::debug!("registered the accessibility preferences panel");
}

struct Page {
    ext: Extension,
    input: Entity<TextInput>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ext = self.ext.clone();
        let palette = yard_ui::palette(cx);
        let panel_background = color("panel_background", cx).unwrap_or(palette.background);
        let preference = |on| if on { "on" } else { "off" };
        v_flex().size_full().p_4().child(
            v_flex()
                .p_4()
                .gap_3()
                .border_1()
                .border_color(palette.border)
                .bg(panel_background)
                .child(Label::new(format!("Theme · {}", active_theme(cx))))
                .child(Label::new(format!(
                    "High contrast · {}",
                    preference(high_contrast(cx))
                )))
                .child(Label::new(format!(
                    "Reduced motion · {}",
                    preference(yard_ui::reduced_motion(cx))
                )))
                .child(Label::new(format!(
                    "Text scale · {:.0}%",
                    yard_ui::text_scale(cx) * 100.
                )))
                .child(Label::new("Muted text").color(TextColor::Muted))
                .child(self.input.clone())
                .child(
                    Button::new("a11y-tour-toast", "Show toast").on_click(move |window, cx| {
                        let _group = tracing::info_span!("a11y-prefs-tour-toast").entered();
                        ext.show_toast(
                            Toast::new(ToastKind::Info, "Accessibility preferences tour"),
                            window,
                            cx,
                        );
                    }),
                ),
        )
    }
}
