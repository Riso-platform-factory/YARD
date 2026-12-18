use super::{COLORS, SIZES, card, group};
use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Rems, Render, Styled as _, Subscription, Window, div,
};
use std::{cell::RefCell, rc::Rc};
use yard_ui::{
    ActionRow, CardScroll, Dropdown, IconButton, IconButtonShape, IconId, IconName, IconSize,
    Space, StatusLine, TextField, TextInputEvent, Tooltip, VirtualList, VirtualListRow, h_flex,
};

struct Grid {
    icons: Vec<IconName>,
    columns: usize,
    size: usize,
    color: usize,
    selected: Option<IconName>,
}

impl Grid {
    fn row_count(&self) -> usize {
        self.icons.len().div_ceil(self.columns)
    }
}

pub(super) struct Gallery {
    search: Entity<TextField>,
    list: Entity<VirtualList>,
    grid: Rc<RefCell<Grid>>,
    _search_changes: Subscription,
}

impl Gallery {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextField::new(window, cx).label("Search by icon ID"));
        let changes = cx.subscribe(&search, |gallery, _, event, cx| {
            if *event == TextInputEvent::Changed {
                gallery.filter(cx);
            }
        });
        let grid = Rc::new(RefCell::new(Grid {
            icons: IconName::ALL.to_vec(),
            columns: 1,
            size: 1,
            color: 0,
            selected: None,
        }));
        let rows = grid.clone();
        let gallery = cx.weak_entity();
        let list = cx.new(|cx| {
            let mut list = VirtualList::new(
                "builtin-icon-rows",
                "Built-in icons",
                grid.borrow().row_count(),
                |index, _| index.into(),
                move |index, _, _, cx| {
                    let grid = rows.borrow();
                    let start = index * grid.columns;
                    let end = (start + grid.columns).min(grid.icons.len());
                    let cells = grid.icons[start..end].iter().copied().map(|name| {
                        let label = IconId::from(name).as_str().to_owned();
                        let gallery = gallery.clone();
                        div()
                            .w(cell_side(cx))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(CardScroll::focus_target(
                                IconButton::new(name as u64, name)
                                    .aria_label(label.clone())
                                    .tooltip(Tooltip::text(label))
                                    .shape(IconButtonShape::Square)
                                    .icon_size(SIZES[grid.size].0)
                                    .icon_color(COLORS[grid.color].0)
                                    .toggle_state(grid.selected == Some(name))
                                    .on_click(move |_, cx| {
                                        cx.stop_propagation();
                                        let _ = gallery.update(cx, |gallery, cx| {
                                            gallery.grid.borrow_mut().selected = Some(name);
                                            gallery.refresh(cx);
                                        });
                                    }),
                            ))
                    });
                    VirtualListRow::new(h_flex().h(cell_side(cx)).children(cells))
                },
                cx,
            );
            list.set_empty_text("No matching icons", cx);
            list
        });
        Self {
            search,
            list,
            grid,
            _search_changes: changes,
        }
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        let _group = tracing::info_span!("icon-set-tour-filter").entered();
        let filter = self.search.read(cx).text().trim().to_ascii_lowercase();
        let matches = {
            let mut grid = self.grid.borrow_mut();
            grid.icons.clear();
            grid.icons.extend(
                IconName::ALL
                    .iter()
                    .copied()
                    .filter(|&name| IconId::from(name).as_str().contains(&filter)),
            );
            grid.icons.len()
        };
        self.reset_rows(cx);
        tracing::debug!(matches, "filtered built-in icons");
    }

    fn reset_rows(&mut self, cx: &mut Context<Self>) {
        let count = self.grid.borrow().row_count();
        self.list.update(cx, |list, cx| list.reset(count, cx));
        cx.notify();
    }

    fn refresh(&self, cx: &mut Context<Self>) {
        self.list.update(cx, |_, cx| cx.notify());
        cx.notify();
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let grid = self.grid.borrow();
        let gallery = cx.weak_entity();
        let size_gallery = gallery.clone();
        let color_gallery = gallery.clone();
        let size = Dropdown::new(
            "icon-set-tour-size",
            "Icon size",
            SIZES.map(|(_, label)| label.into()).into(),
            Some(grid.size),
        )
        .on_select(move |index, _, cx| {
            let _ = size_gallery.update(cx, |gallery, cx| {
                gallery.grid.borrow_mut().size = index;
                gallery.refresh(cx);
            });
        });
        let color = Dropdown::new(
            "icon-set-tour-color",
            "Icon color",
            COLORS.map(|(_, label)| label.into()).into(),
            Some(grid.color),
        )
        .on_select(move |index, _, cx| {
            let _ = color_gallery.update(cx, |gallery, cx| {
                gallery.grid.borrow_mut().color = index;
                gallery.refresh(cx);
            });
        });
        let count = format!(
            "{} of {}",
            comma_count(grid.icons.len()),
            comma_count(IconName::ALL.len()),
        );
        let selection = grid
            .selected
            .map(|name| StatusLine::new(format!("Selected: {} ({name:?})", IconId::from(name))));
        let columns = grid.columns;
        let cell_width = cell_side(cx).to_pixels(window.rem_size());
        let viewport = div()
            .debug_selector(|| "icon-set-tour-grid".into())
            .w_full()
            .h(Space::S48.rems(cx) * 8.)
            .child(self.list.clone())
            .on_children_prepainted(move |bounds, _, cx| {
                let available = bounds[0].size.width / cell_width;
                let columns_for_width = (available.floor() as usize).max(1);
                if columns_for_width != columns {
                    let gallery = gallery.clone();
                    cx.defer(move |cx| {
                        let _ = gallery.update(cx, |gallery, cx| {
                            gallery.grid.borrow_mut().columns = columns_for_width;
                            gallery.reset_rows(cx);
                        });
                    });
                }
            });
        card().child(CardScroll::reveal_group(
            group(0, "Icon gallery", cx)
                .child(CardScroll::focus_target(
                    div()
                        .debug_selector(|| "icon-set-tour-search".into())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.search.focus_handle(cx).focus(window, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .child(self.search.clone()),
                ))
                .child(
                    ActionRow::new()
                        .child(CardScroll::focus_target(size))
                        .child(CardScroll::focus_target(color)),
                )
                .child(CardScroll::focus_target(viewport))
                .child(
                    div()
                        .debug_selector(|| "icon-set-tour-group-0-status".into())
                        .child(StatusLine::new(count)),
                )
                .children(selection),
        ))
    }
}

fn cell_side(cx: &App) -> Rems {
    IconSize::XLarge.rems() + Space::S8.rems(cx) * 2.
}

fn comma_count(count: usize) -> String {
    // The built-in icon catalog fits in four digits.
    if count < 1_000 {
        count.to_string()
    } else {
        format!("{},{:03}", count / 1_000, count % 1_000)
    }
}
