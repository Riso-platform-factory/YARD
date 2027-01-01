use super::{Spellcheck, SpellcheckError, SpellcheckField, SpellcheckStatus, report_error};
use crate::{
    Menu, TextArea, TextField, TextInput,
    text_menu::{MenuSection, SuggestionFits},
};
use gpui::{
    App, AppContext as _, Context, Entity, Pixels, Point, Subscription, UnderlineStyle, Window, px,
};
use std::ops::Range;
use theme::ActiveTheme as _;

#[derive(Default)]
pub(crate) struct EditorSpellcheck {
    option: Spellcheck,
    field: Option<(Entity<SpellcheckField>, Subscription)>,
    visible: Vec<Range<usize>>,
    visible_scratch: Vec<Range<usize>>,
    revision: u64,
}

impl EditorSpellcheck {
    pub(crate) fn menu<E: 'static>(
        &self,
        hit: impl Fn(&Range<usize>) -> bool,
        fits: Option<SuggestionFits<E>>,
        replace: fn(&mut E, Range<usize>, &str, &mut Window, &mut Context<E>),
        cx: &mut Context<E>,
    ) -> Option<MenuSection> {
        let (field, _) = self.field.as_ref()?;
        let spelling = field.read(cx);
        let range = spelling.misspellings().iter().find(|range| hit(range))?;
        let target = spelling.action_target(range.clone())?;
        let suggestions = field.update(cx, |field, cx| field.suggestions(&target, cx));
        let field = field.downgrade();
        let editor = cx.weak_entity();
        Some(Box::new(move |menu, cx| {
            let replacement_field = field.clone();
            let replacement_target = target.clone();
            let rows = cx.spawn(async move |cx| {
                let mut suggestions = suggestions.await;
                if let Some(fits) = fits
                    && !suggestions.is_empty()
                {
                    cx.update(|cx| {
                        if let Some(field) = replacement_field.upgrade()
                            && field.read(cx).is_current_target(&replacement_target)
                            && let Some(editor) = editor.upgrade()
                        {
                            let editor = editor.read(cx);
                            suggestions.retain(|suggestion| {
                                fits(editor, &replacement_target.range, suggestion)
                            });
                        } else {
                            suggestions.clear();
                        }
                    });
                }
                let mut rows = Menu::new("spelling-suggestions");
                if suggestions.is_empty() {
                    return rows
                        .entry(
                            cx.update(|cx| yard_i18n::t(cx, "yard_ui.spellcheck_no_suggestions")),
                            |_, _| {},
                        )
                        .disabled(true);
                }
                for suggestion in suggestions {
                    let editor = editor.clone();
                    let field = replacement_field.clone();
                    let target = replacement_target.clone();
                    rows = rows.entry(suggestion.clone(), move |window, cx| {
                        if field
                            .upgrade()
                            .is_some_and(|field| field.read(cx).is_current_target(&target))
                        {
                            // Fails only when the view or window has gone.
                            editor
                                .update(cx, |editor, cx| {
                                    replace(editor, target.range.clone(), &suggestion, window, cx);
                                })
                                .ok();
                        }
                    });
                }
                rows
            });
            let ignore_field = field.clone();
            let ignore_target = target.clone();
            let menu = menu
                .entry(
                    yard_i18n::t(cx, "yard_ui.spellcheck_suggestions_loading"),
                    |_, _| {},
                )
                .disabled(true)
                .entry(
                    yard_i18n::t(cx, "yard_ui.spellcheck_ignore"),
                    move |_, cx| {
                        // Fails only when the view or window has gone.
                        ignore_field
                            .update(cx, |field, cx| field.ignore_word(&ignore_target, cx))
                            .ok();
                    },
                )
                .entry(
                    yard_i18n::t(cx, "yard_ui.spellcheck_learn"),
                    move |window, cx| {
                        if let Ok(learn) =
                            field.update(cx, |field, cx| field.learn_word(&target, cx))
                        {
                            window
                                .spawn(cx, async move |cx| {
                                    if learn.await == Err(SpellcheckError::Storage) {
                                        // Fails only when the view or window has gone.
                                        cx.update(|window, cx| {
                                            report_error(SpellcheckError::Storage, window, cx)
                                        })
                                        .ok();
                                    }
                                })
                                .detach();
                        }
                    },
                )
                .separator();
            (menu, rows)
        }))
    }

    pub(crate) fn active(&self) -> bool {
        self.option != Spellcheck::Off
    }

    pub(crate) fn refresh_eligibility<T: 'static>(&mut self, eligible: bool, cx: &mut Context<T>) {
        let option = if eligible {
            self.option.clone()
        } else {
            Spellcheck::Off
        };
        if let Some((field, _)) = &self.field {
            if field.read(cx).option == option {
                return;
            }
            field.update(cx, |field, cx| {
                if option == Spellcheck::Off {
                    self.visible.clear();
                    field.set_visible_ranges("", &[], self.revision, cx);
                }
                field.set_spellcheck(option, cx);
            });
        } else if option != Spellcheck::Off {
            let field = cx.new(|cx| SpellcheckField::new(option, cx));
            let observe = cx.observe(&field, |_, _, cx| cx.notify());
            self.field = Some((field, observe));
        }
    }

    pub(crate) fn changed<T: 'static>(&mut self, cx: &mut Context<T>) {
        self.revision = self.revision.wrapping_add(1);
        if let Some((field, _)) = &self.field
            && field.read(cx).option != Spellcheck::Off
        {
            self.visible.clear();
            field.update(cx, |field, cx| field.invalidate_document(self.revision, cx));
        }
    }

    pub(crate) fn update<T: 'static>(
        &mut self,
        eligible: bool,
        text: &str,
        visible: impl FnOnce(&mut Vec<Range<usize>>),
        cx: &mut Context<T>,
    ) {
        self.refresh_eligibility(eligible, cx);
        if let Some((field, _)) = &self.field
            && eligible
            && self.active()
        {
            let ranges = &mut self.visible_scratch;
            ranges.clear();
            visible(ranges);
            ranges.sort_unstable_by_key(|range| range.start);
            let mut count = 0;
            for index in 0..ranges.len() {
                if count > 0 && ranges[index].start <= ranges[count - 1].end {
                    ranges[count - 1].end = ranges[count - 1].end.max(ranges[index].end);
                } else {
                    ranges[count] = ranges[index].clone();
                    count += 1;
                }
            }
            ranges.truncate(count);
            if self.visible != *ranges {
                std::mem::swap(&mut self.visible, ranges);
                field.update(cx, |field, cx| {
                    field.set_visible_ranges(text, &self.visible, self.revision, cx)
                });
            }
        }
    }

    fn status(&self, eligible: bool, cx: &App) -> SpellcheckStatus {
        if !eligible || self.option == Spellcheck::Off {
            return SpellcheckStatus::Off;
        }
        self.field
            .as_ref()
            .map_or(SpellcheckStatus::Checking, |(field, _)| {
                field.read(cx).status()
            })
    }

    pub(crate) fn paint<I: Iterator<Item = (Point<Pixels>, Pixels)>>(
        &self,
        window: &mut Window,
        cx: &App,
        mut fragments: impl FnMut(Range<usize>) -> I,
    ) {
        let Some((field, _)) = &self.field else {
            return;
        };
        let marks = field.read(cx).misspellings();
        if marks.is_empty() {
            return;
        }
        let style = UnderlineStyle {
            color: Some(cx.theme().status().warning),
            thickness: px(1.), // ui-rules: 1 px spelling underline
            wavy: true,
        };
        let clip = window.content_mask().bounds;
        for range in marks {
            for (origin, width) in fragments(range.clone()) {
                if width > Pixels::ZERO && origin.x < clip.right() && origin.x + width > clip.left()
                {
                    window.paint_underline(origin, width, &style);
                }
            }
        }
    }
}

impl TextInput {
    /// Enables local spellchecking for this input.
    pub fn spellcheck(mut self, option: Spellcheck) -> Self {
        self.spelling.option = option;
        self
    }

    /// Changes the spelling option for the current input.
    pub fn set_spellcheck(&mut self, option: Spellcheck, cx: &mut Context<Self>) {
        self.spelling.option = option;
        self.spelling
            .refresh_eligibility(self.spelling_eligible(), cx);
        cx.notify();
    }

    /// Reports the language resolution status, or Off while spelling is suspended.
    pub fn spellcheck_status(&self, cx: &App) -> SpellcheckStatus {
        self.spelling.status(self.spelling_eligible(), cx)
    }
}

impl TextArea {
    /// Enables local spellchecking for this text area.
    pub fn spellcheck(mut self, option: Spellcheck) -> Self {
        self.spelling.option = option;
        self
    }

    /// Changes the spelling option for the current text area.
    pub fn set_spellcheck(&mut self, option: Spellcheck, cx: &mut Context<Self>) {
        self.spelling.option = option;
        self.spelling
            .refresh_eligibility(self.spelling_eligible(), cx);
        cx.notify();
    }

    /// Reports the language resolution status, or Off while spelling is suspended.
    pub fn spellcheck_status(&self, cx: &App) -> SpellcheckStatus {
        self.spelling.status(self.spelling_eligible(), cx)
    }
}

#[derive(Default)]
pub(crate) struct FieldSpellcheck {
    option: Option<Spellcheck>,
    observation: Option<Subscription>,
}

impl FieldSpellcheck {
    pub(crate) fn apply(&mut self, input: &Entity<TextInput>, cx: &mut Context<TextField>) {
        if let Some(option) = self.option.take() {
            self.set(input, option, cx);
        }
    }

    fn set(&mut self, input: &Entity<TextInput>, option: Spellcheck, cx: &mut Context<TextField>) {
        self.observation =
            (option != Spellcheck::Off).then(|| cx.observe(input, |_, _, cx| cx.notify()));
        input.update(cx, |input, cx| input.set_spellcheck(option, cx));
    }
}

impl TextField {
    /// Enables local spellchecking for the field's editor.
    pub fn spellcheck(mut self, option: Spellcheck) -> Self {
        self.spelling.option = Some(option);
        self
    }

    /// Changes the spelling option for the field's editor.
    pub fn set_spellcheck(&mut self, option: Spellcheck, cx: &mut Context<Self>) {
        self.configure_input(cx);
        self.spelling.option = None;
        self.spelling.set(&self.input().clone(), option, cx);
        cx.notify();
    }

    /// Reports the status of the field's editor.
    pub fn spellcheck_status(&self, cx: &App) -> SpellcheckStatus {
        self.input().read(cx).spellcheck_status(cx)
    }
}
