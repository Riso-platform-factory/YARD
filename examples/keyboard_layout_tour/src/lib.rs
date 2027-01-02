//! The keyboard-layouts tour, loaded as `keyboard_layout_tour` in
//! `cargo run -p yard dev`. Without `KEYBOARD_LAYOUT_TOUR` it contributes
//! nothing. With `KEYBOARD_LAYOUT_TOUR=1` it binds three shortcuts whose
//! characters move between layouts, and shows a card with the current layout,
//! the number of bindings, and the last action one of them fired. The card
//! updates when the layout changes.

#![cfg(feature = "dev")]

use gpui::{
    Action, App, AppContext, Context, Global, InteractiveElement, IntoElement, ParentElement,
    Render, Styled, Subscription, Window, div,
};
use yard_shell::Extension;
use yard_ui::{
    Card as TourCard, CardScroll, Headline, HeadlineSize, Label, SectionHeader, Space, StatusLine,
    v_flex,
};

gpui::actions!(keyboard_layout_tour, [Bracket, ShiftZ, Backtick]);

/// The three shortcuts, as written for the US layout.
#[cfg(target_os = "macos")]
const SHORTCUTS: [&str; 3] = ["cmd-[", "cmd-shift-z", "ctrl-`"];
#[cfg(not(target_os = "macos"))]
const SHORTCUTS: [&str; 3] = ["ctrl-[", "ctrl-shift-z", "ctrl-`"];

/// The last action a shortcut fired.
#[derive(Default)]
struct LastAction(Option<&'static str>, usize);

impl Global for LastAction {}

pub fn init(cx: &mut App, ext: &Extension) {
    let owner = ext.clone();
    let installed = std::rc::Rc::new(std::cell::Cell::new(false));
    crate::tour_page::register_with(
        cx,
        ext,
        "keyboard_layout_tour",
        "Keyboard layout",
        "KEYBOARD_LAYOUT_TOUR",
        &["1"],
        move |_selected_case, _window, cx| {
            let ext = &owner;

            let _group = tracing::info_span!("keyboard-layout-tour-init").entered();
            if !installed.replace(true) {
                cx.set_global(LastAction::default());
                let [bracket, shift_z, backtick] = SHORTCUTS;
                ext.bind_keys(
                    cx,
                    &[
                        (bracket, Box::new(Bracket), "Shell"),
                        (shift_z, Box::new(ShiftZ), "Shell"),
                        (backtick, Box::new(Backtick), "Shell"),
                    ],
                );
                ext.on_action(cx, |action: &Bracket, window, cx| fired(action, window, cx));
                ext.on_action(cx, |action: &ShiftZ, window, cx| fired(action, window, cx));
                ext.on_action(cx, |action: &Backtick, window, cx| {
                    fired(action, window, cx)
                });
            }
            let (view, card): (gpui::AnyView, _) = {
                let card = cx.new(Card::new);
                let view = cx
                    .new(|_| CardScroll::new(card.clone()).with_title(|_| "Keyboard layout".into()))
                    .into();
                (view, card)
            };

            tracing::debug!("placed the keyboard layout tour card");
            Some(crate::tour_page::Content::holding(
                view,
                card,
                |card, cx| card.stop(cx),
                |card, cx| {
                    *card = Card::new(cx);
                },
            ))
        },
    );
}

fn fired(action: &dyn Action, window: &Window, cx: &mut App) {
    if cx.global::<LastAction>().1 == 0
        || !yard_shell::open_pages(window, cx)
            .iter()
            .any(|page| page == "tour:keyboard_layout_tour")
    {
        cx.propagate();
        return;
    }
    let name = action.name();
    let _group = tracing::info_span!("keyboard-layout-tour-action", action = name).entered();
    cx.global_mut::<LastAction>().0 = Some(name);
    tracing::debug!("fired");
}

struct Card {
    _layout: Option<Subscription>,
    _last_action: Option<Subscription>,
}

impl Card {
    fn stop(&mut self, cx: &mut App) {
        self._layout = None;
        self._last_action = None;
        cx.global_mut::<LastAction>().1 = cx.global::<LastAction>().1.saturating_sub(1);
    }
    fn new(cx: &mut Context<Self>) -> Self {
        cx.global_mut::<LastAction>().1 += 1;
        // The keymap rebuilds the bindings in its own callback, subscribed at
        // startup before this one, so the count shown is the rebuilt one.
        let card = cx.weak_entity();
        let layout = cx.on_keyboard_layout_change(move |cx| {
            let _group = tracing::info_span!(
                "keyboard-layout-tour-layout",
                layout = cx.keyboard_layout().id()
            )
            .entered();
            tracing::debug!(
                name = cx.keyboard_layout().name(),
                bindings = cx.key_bindings().borrow().bindings().count(),
                "shown"
            );
            let _ = card.update(cx, |_, cx| cx.notify());
        });
        Self {
            _layout: Some(layout),
            _last_action: Some(cx.observe_global::<LastAction>(|_, cx| cx.notify())),
        }
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = cx.keyboard_layout();
        let bindings = cx.key_bindings().borrow().bindings().count();
        let last = cx.global::<LastAction>().0.unwrap_or("none yet");
        TourCard::new()
            .debug_selector(|| "keyboard-layout-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "keyboard-layout-tour-title".into())
                    .child(Headline::new("Keyboard layout").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "keyboard-layout-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Current layout")
                            .debug_selector("keyboard-layout-tour-group-0-heading"),
                    )
                    .child(Label::new(format!("Layout id: {}", layout.id())))
                    .child(Label::new(format!("Layout name: {}", layout.name())))
                    .child(Label::new(format!("Bindings: {bindings}")))
                    .child(Label::new(format!(
                        "Shortcuts: {}",
                        SHORTCUTS.join("  ·  ")
                    )))
                    .child(
                        div()
                            .debug_selector(|| "keyboard-layout-tour-group-0-status".into())
                            .child(StatusLine::new(format!("Last action: {last}"))),
                    ),
            ))
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
