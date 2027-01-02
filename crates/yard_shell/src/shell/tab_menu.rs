use super::*;

pub(super) fn layout(
    tab: yard_ui::Tab,
    clicked: NodeId,
    tabs: WeakEntity<TabsView>,
    parent: NodeId,
    item_tabs: bool,
) -> yard_ui::Tab {
    attach(
        tab,
        clicked,
        item_tabs,
        move |window, cx| {
            let state = state_of(window.window_handle().window_id(), cx);
            let (Some(tabs), Some(state)) = (tabs.upgrade(), state) else {
                return Vec::new();
            };
            let state = state.borrow();
            tabs.read(cx)
                .shown(&state, cx, Emptiness::Ask)
                .into_iter()
                .map(|id| {
                    let closable = tab_closable(&state, &id, item_tabs, cx);
                    (id, closable)
                })
                .collect()
        },
        move |ids, window, cx| {
            if item_tabs {
                if let Some(node) = ids.front() {
                    close_item_clicked(&parent, node, window, cx);
                }
            } else {
                tab_close::request_many(ids, "menu", window, cx);
            }
        },
    )
}

#[derive(Clone, Copy)]
enum Close {
    Tab,
    Others,
    Left,
    Right,
    All,
}

impl Close {
    fn targets<'a, Id: Eq>(
        self,
        tabs: &'a [(Id, bool)],
        clicked: &Id,
    ) -> impl Iterator<Item = &'a Id> {
        let at = tabs.iter().position(|(id, _)| id == clicked);
        tabs.iter()
            .enumerate()
            .filter_map(move |(index, (id, closable))| {
                let at = at?;
                let include = match self {
                    Self::Tab => index == at,
                    Self::Others => index != at,
                    Self::Left => index < at,
                    Self::Right => index > at,
                    Self::All => true,
                };
                (*closable && include).then_some(id)
            })
    }
}

pub(super) fn attach<Id: Clone + Eq + 'static>(
    tab: yard_ui::Tab,
    clicked: Id,
    item_tabs: bool,
    strip: impl Fn(&Window, &App) -> Vec<(Id, bool)> + Clone + 'static,
    close: impl Fn(VecDeque<Id>, &mut Window, &mut App) + Clone + 'static,
) -> yard_ui::Tab {
    tab.context_menu(move |menu, window, cx| {
        let _scope = window_context(window, cx);
        let tabs = strip(window, cx);
        let disabled = |which: Close| which.targets(&tabs, &clicked).next().is_none();
        let run = |which: Close| {
            let clicked = clicked.clone();
            let strip = strip.clone();
            let close = close.clone();
            move |window: &mut Window, cx: &mut App| {
                let _scope = window_context(window, cx);
                let tabs = strip(window, cx);
                let ids = which.targets(&tabs, &clicked).cloned().collect();
                close(ids, window, cx);
            }
        };
        let Some(focus) = window.focused(cx).or_else(|| {
            let state = state_of(window.window_handle().window_id(), cx)?;
            state.borrow().root_focus_handle.clone()
        }) else {
            return menu;
        };
        let menu = menu.guarded_action(
            yard_i18n::t(cx, "yard_shell.tab_menu.close"),
            Box::new(CloseTab),
            focus,
            disabled(Close::Tab),
            run(Close::Tab),
        );
        if item_tabs {
            return menu;
        }
        menu.entry(
            yard_i18n::t(cx, "yard_shell.tab_menu.others"),
            run(Close::Others),
        )
        .disabled(disabled(Close::Others))
        .separator()
        .entry(
            yard_i18n::t(cx, "yard_shell.tab_menu.left"),
            run(Close::Left),
        )
        .disabled(disabled(Close::Left))
        .entry(
            yard_i18n::t(cx, "yard_shell.tab_menu.right"),
            run(Close::Right),
        )
        .disabled(disabled(Close::Right))
        .separator()
        .entry(yard_i18n::t(cx, "yard_shell.tab_menu.all"), run(Close::All))
        .disabled(disabled(Close::All))
    })
}
