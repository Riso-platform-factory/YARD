//! Wraps Zed's `ui` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use gpui::{Action, App, FocusHandle, IntoElement, RenderOnce, Window};

/// How the keys bound to an action are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyHintStyle {
    #[default]
    Default,
    Label,
}

/// The keys bound to an action, drawn as Zed draws them.
#[derive(IntoElement)]
pub struct KeyHint {
    inner: ui::KeyBinding,
    label_color: Option<ui::Color>,
}

impl KeyHint {
    pub fn for_action(action: &dyn Action, cx: &App) -> Self {
        Self {
            inner: ui::KeyBinding::for_action(action, cx),
            label_color: None,
        }
    }

    pub fn for_action_in(action: &dyn Action, focus: &FocusHandle, cx: &App) -> Self {
        Self {
            inner: ui::KeyBinding::for_action_in(action, focus, cx),
            label_color: None,
        }
    }

    pub fn style(mut self, style: KeyHintStyle) -> Self {
        self.inner = self.inner.style(match style {
            KeyHintStyle::Default => ui::KeyBindingStyle::Default,
            KeyHintStyle::Label => ui::KeyBindingStyle::Label,
        });
        self
    }

    pub(crate) fn label_color(mut self, color: ui::Color) -> Self {
        self.label_color = Some(color);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.inner = self.inner.disabled(disabled);
        self
    }
}

impl RenderOnce for KeyHint {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        match self.label_color {
            // In forced colors the control sets its foreground on hover and focus.
            Some(_) if crate::forced_colors_active(cx) => self
                .inner
                .color(ui::Color::Custom(window.text_style().color)),
            Some(color) => self.inner.color(color),
            None => self.inner,
        }
    }
}

/// The keys bound to an action as platform-specific words.
pub fn key_hint_text(action: &dyn Action, window: &Window, cx: &App) -> Option<String> {
    let key_binding = window.highest_precedence_binding_for_action(action)?;
    Some(ui::text_for_keybinding_keystrokes(
        key_binding.keystrokes(),
        cx,
    ))
}
