use crate::{TextField, TextInput};
use gpui::{App, Context, Entity, Pixels, Point, Window};
use std::ops::Range;

#[derive(Default)]
pub(crate) struct EditorSpellcheck {}

impl EditorSpellcheck {
    pub(crate) fn active(&self) -> bool {
        false
    }

    pub(crate) fn changed<T>(&mut self, _: &mut Context<T>) {}

    pub(crate) fn refresh_eligibility<T>(&mut self, _: bool, _: &mut Context<T>) {}

    pub(crate) fn update<T>(
        &mut self,
        _: bool,
        _: &str,
        _: impl FnOnce(&mut Vec<Range<usize>>),
        _: &mut Context<T>,
    ) {
    }

    pub(crate) fn paint<I: Iterator<Item = (Point<Pixels>, Pixels)>>(
        &self,
        _: &mut Window,
        _: &App,
        _: impl FnMut(Range<usize>) -> I,
    ) {
    }
}

#[derive(Default)]
pub(crate) struct FieldSpellcheck {}

impl FieldSpellcheck {
    pub(crate) fn apply(&mut self, _: &Entity<TextInput>, _: &mut Context<TextField>) {}
}
