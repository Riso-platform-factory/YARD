use crate::IconId;
use gpui::{App, Global, Hsla, Pixels};
use std::cell::RefCell;

#[derive(Clone, Debug)]
pub struct IconDraw {
    pub id: IconId,
    pub bytes: &'static [u8],
    pub size: Pixels,
    pub color: Hsla,
}

#[derive(Default)]
struct IconDraws(RefCell<Vec<IconDraw>>);

impl Global for IconDraws {}

pub fn icon_draws_for_test(cx: &App) -> Vec<IconDraw> {
    cx.try_global::<IconDraws>()
        .map_or_else(Vec::new, |draws| draws.0.borrow().clone())
}

pub fn clear_icon_draws_for_test(cx: &mut App) {
    if let Some(draws) = cx.try_global::<IconDraws>() {
        draws.0.borrow_mut().clear();
    }
}

pub(super) fn record(cx: &mut App, draw: IconDraw) {
    if cx.try_global::<IconDraws>().is_none() {
        cx.set_global(IconDraws::default());
    }
    cx.global::<IconDraws>().0.borrow_mut().push(draw);
}
