//! Block drawing and shared rich-text layout, with one document selection.
use super::*;
use crate::{
    Divider, HeadlineSize, Icon, IconButton, IconName, IconSize, Label, LabelSize, TextColor,
    Tooltip,
    a11y_producer::{produce, synthetic},
    h_flex,
    rich_text::style_link,
    text_area::{
        actions::*,
        layout::{Layout, LayoutKey},
    },
    theming::rich_text_keys::{ClearSelection, KEY_CONTEXT},
    v_flex,
};
use gpui::accesskit::{Action, ActionData, Node, Role, Toggled};
use gpui::prelude::FluentBuilder;
use model::Kind;
use pulldown_cmark::Alignment;
use theme::ActiveTheme;

// AccessKit adapter gaps at the pin: macOS omits heading levels, and none of
// the adapters supplies table navigation. Publish the semantic properties
// here so they are ready when the upstream adapters support them.

#[derive(Default, Clone, Copy)]
struct Counts {
    quote: usize,
    item: usize,
    task: usize,
    code: usize,
    table: usize,
    rule: usize,
    link: usize,
}

fn selector(element: Div, name: String) -> Div {
    element.debug_selector(move || name.clone())
}

impl Render for Markdown {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rendered = self.build_blocks(window, cx);
        let mut root = v_flex()
            .id("markdown-view")
            .debug_selector(|| "markdown-view".into())
            .w_full()
            .min_w_0()
            .flex_none()
            .relative()
            .role(Role::Document)
            .aria_label(self.label.clone())
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event, window, cx| this.mouse_down(event, window, cx)),
            )
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if matches!(event.button, MouseButton::Left | MouseButton::Right)
                    && !crate::menu::menu_contains_point(event.position, window, cx)
                    && !this.selection.selection().is_empty()
                {
                    this.selection.move_to(this.selection.cursor());
                    this.changed(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy("key", cx)))
            .on_action(cx.listener(
                |this, _: &crate::rich_text::selectable::CopySelectionFromMenu, _, cx| {
                    this.copy("menu", cx)
                },
            ))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| this.select_all(window, cx)))
            .on_action(cx.listener(|this, _: &ClearSelection, window, cx| {
                if this.selection.selection().is_empty() {
                    cx.propagate();
                } else {
                    this.selection.move_to(this.selection.cursor());
                    this.changed(window, cx);
                }
            }))
            .on_a11y_action(Action::SetTextSelection, {
                let entity = cx.weak_entity();
                move |data, window, cx| {
                    if let Some(ActionData::SetTextSelection(selection)) = data {
                        // Fails only when the view or window has gone.
                        entity
                            .update(cx, |this, cx| {
                                this.apply_a11y_selection_by_id(*selection, window, cx)
                            })
                            .ok();
                    }
                }
            });
        macro_rules! motions {
            ($($action:ty => $motion:ident),+ $(,)?) => { root = root$(.on_action(cx.listener(|this, _: &$action, window, cx| this.extend(Motion::$motion, window, cx))))+; };
        }
        motions!(SelectLeft => Left, SelectRight => Right, SelectUp => Up, SelectDown => Down, SelectWordLeft => WordLeft, SelectWordRight => WordRight, SelectRowStart => RowStart, SelectRowEnd => RowEnd, SelectTextStart => TextStart, SelectTextEnd => TextEnd);
        for (index, block) in self.blocks.iter().enumerate() {
            let mut wrapper = selector(div(), format!("markdown-block-{index}")).w_full();
            if matches!(block.kind, Kind::Heading(_)) {
                wrapper = wrapper.mt(Space::S16.rems(cx));
            } else if index > 0 {
                wrapper = wrapper.mt(Space::S8.rems(cx));
            }
            if index + 1 == self.blocks.len() && matches!(block.kind, Kind::Heading(_)) {
                wrapper = wrapper.pb(Space::S8.rems(cx));
            }
            root = root.child(wrapper.child(rendered.remove(&block.key).unwrap()));
        }
        let entity = cx.entity();
        let prepaint_entity = entity.clone();
        root = root.child(
            canvas(
                move |_, window, cx| {
                    let this = prepaint_entity.read(cx);
                    if this.reveal.replace(false)
                        && let Some(leaf) =
                            leaf_at_offset(&this.text_leaves, this.selection.cursor(), false)
                        && let Some((bounds, layout)) = leaf.frame.borrow().as_ref()
                    {
                        let offset = this
                            .selection
                            .cursor()
                            .saturating_sub(leaf.start)
                            .min(leaf.content.plain_text().len());
                        let row = layout.row_of(offset, Affinity::Downstream);
                        let mut origin = layout.row_origin(bounds.origin, row);
                        origin.x += layout.x_in_row(row, offset);
                        window.request_autoscroll(Bounds::new(
                            origin,
                            size(Space::S2.px(window, cx), layout.line_height()),
                        ));
                    }
                    if this.press.is_some()
                        && let Some(position) = this.pointer
                    {
                        window.request_autoscroll(Bounds::new(
                            position,
                            size(Space::S2.px(window, cx), Space::S2.px(window, cx)),
                        ));
                    }
                },
                move |_, _, window, _| {
                    let weak = entity.downgrade();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            // Fails only when the view or window has gone.
                            weak.update(cx, |this, cx| this.drag(event, window, cx))
                                .ok();
                        }
                    });
                    let weak = entity.downgrade();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                            // Fails only when the view or window has gone.
                            weak.update(cx, |this, cx| {
                                if let Some(Press {
                                    start,
                                    link: Some((leaf, link)),
                                }) = this.press.take()
                                    && this.link_at(event.position) == Some((leaf, link))
                                    && !moved_past(start, event.position, Space::S4.px(window, cx))
                                {
                                    this.open_link(leaf, link, "click", window, cx);
                                }
                                this.press = None;
                                this.autoscroll = None;
                            })
                            .ok();
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        );
        if self.menu_enabled {
            let entity = cx.weak_entity();
            root = crate::menu::attach_context_menu(root, true, move |position, window, cx| {
                entity
                    .update(cx, |this, cx| this.menu(position, window, cx))
                    .ok()
                    .flatten()
            });
        }
        if self.focus.is_focused(window) && window.last_input_was_keyboard() {
            root = root.child(crate::control_shell::control_row_focus_ring(cx));
        }
        let keys: Vec<_> = self.blocks.iter().map(|block| block.key).collect();
        let state = self.state.clone();
        let entity = cx.entity();
        produce(root, move |root_id, node, _, cx| {
            node.set_read_only();
            node.add_action(Action::SetTextSelection);
            let children: Vec<_> = {
                let state = state.borrow();
                keys.iter().filter_map(|key| state.get(key)?.id).collect()
            };
            node.set_children(children);
            let this = entity.read(cx);
            if this.text_leaves.is_empty() {
                let id = synthetic(root_id, "empty-text");
                let mut run = Node::new(Role::TextRun);
                run.set_value("");
                run.set_character_lengths(Vec::<u8>::new());
                node.push_child(id);
                return vec![(id, run)];
            }
            if let (Some(anchor), Some(focus)) = (
                this.selection_position(this.selection.anchor()),
                this.selection_position(this.selection.cursor()),
            ) {
                node.set_text_selection(TextSelection { anchor, focus });
            }
            Vec::new()
        })
        .with_explicit_child_order()
    }
}

impl Markdown {
    fn build_blocks(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> HashMap<u64, AnyElement> {
        type Item = Option<(usize, usize, Option<u64>)>;
        type Cell = Option<(usize, usize, bool, Alignment)>;
        let mut stack: Vec<(&Block, usize, Item, Cell, bool)> = self
            .blocks
            .iter()
            .rev()
            .map(|block| (block, 0, None, None, false))
            .collect();
        let mut plans = Vec::new();
        let mut counts = Counts::default();
        let mut widths = HashMap::new();
        let mut cell_alignments = HashMap::new();
        while let Some((block, depth, item, cell, in_item)) = stack.pop() {
            plans.push((block, depth, item, cell, counts, in_item));
            if let Kind::Table(align) = &block.kind {
                let mut total = Pixels::ZERO;
                for column in 0..align.len() {
                    let mut width = Pixels::ZERO;
                    for (row, cells) in block.children.iter().enumerate() {
                        if let Some(leaf) = cells
                            .children
                            .get(column)
                            .and_then(|cell| cell.leaf.as_ref())
                        {
                            let element = TextElement {
                                leaf: leaf.clone(),
                                entity: cx.entity(),
                                muted: leaf.muted,
                                header: row == 0,
                                align: align[column],
                                first_link: 0,
                                #[cfg(any(test, feature = "test-support"))]
                                count: self.laid_out.clone(),
                            };
                            let layout = element.shape(Pixels::MAX, window, cx);
                            width = width.max(
                                (0..layout.row_count())
                                    .map(|row| layout.row_width(row))
                                    .fold(Pixels::ZERO, Pixels::max),
                            );
                        }
                    }
                    let natural = width;
                    let width = (width + Space::S8.px(window, cx) * 2. + Space::S2.px(window, cx))
                        .min(Space::S48.px(window, cx) * 6.);
                    total += width;
                    for row in &block.children {
                        if let Some(cell) = row.children.get(column) {
                            widths.insert(cell.key, (width, block.children.len(), align.len()));
                            cell_alignments.insert(cell.key, align[column]);
                            if let Some(leaf) = &cell.leaf {
                                leaf.final_width.set(Some(
                                    natural.min(
                                        (Space::S48.px(window, cx) * 6.
                                            - Space::S8.px(window, cx) * 2.
                                            - Space::S2.px(window, cx))
                                        .max(Pixels::ZERO),
                                    ),
                                ));
                            }
                        }
                    }
                }
                widths.insert(block.key, (total, block.children.len(), align.len()));
            }

            match block.kind {
                Kind::Quote => counts.quote += 1,
                Kind::Item => {
                    counts.item += 1;
                    counts.task += usize::from(block.task.is_some());
                }
                Kind::Code(_) => counts.code += 1,
                Kind::Table(_) => counts.table += 1,
                Kind::Rule => counts.rule += 1,
                _ => {}
            }
            if let Some(leaf) = &block.leaf {
                counts.link += leaf.links.len();
            }
            for (index, child) in block.children.iter().enumerate().rev() {
                let item = if let Kind::List(start) = block.kind {
                    Some((index, block.children.len(), start))
                } else {
                    None
                };
                let child_cell = match &block.kind {
                    Kind::Table(_) => Some((index, 0, index == 0, Alignment::None)),
                    Kind::Row => {
                        cell.map(|(row, _, header, _)| (row, index, header, Alignment::None))
                    }
                    _ => None,
                };
                stack.push((
                    child,
                    depth + usize::from(matches!(block.kind, Kind::List(_))),
                    item,
                    child_cell,
                    matches!(block.kind, Kind::Item),
                ));
            }
        }
        let mut rendered = HashMap::new();
        for (block, depth, item, mut cell, mut counts, in_item) in plans.into_iter().rev() {
            if matches!(block.kind, Kind::Row) {
                continue;
            }
            if let Some((row, column, header, _)) = cell {
                cell = Some((row, column, header, cell_alignments[&block.key]));
            }
            let element = self.block(
                block,
                depth,
                item,
                cell,
                &mut counts,
                window,
                cx,
                &mut rendered,
                &widths,
                in_item,
            );
            rendered.insert(block.key, element);
        }
        rendered
    }

    #[allow(clippy::too_many_arguments)]
    fn block(
        &self,
        block: &Block,
        depth: usize,
        item: Option<(usize, usize, Option<u64>)>,
        cell: Option<(usize, usize, bool, Alignment)>,
        counts: &mut Counts,
        window: &mut Window,
        cx: &mut Context<Self>,
        rendered: &mut HashMap<u64, AnyElement>,
        widths: &HashMap<u64, (Pixels, usize, usize)>,
        in_item: bool,
    ) -> AnyElement {
        let mut role = match block.kind {
            Kind::Paragraph => Role::Paragraph,
            Kind::Heading(_) => Role::Heading,
            Kind::List(_) => Role::List,
            Kind::Item => Role::ListItem,
            Kind::Quote => Role::Blockquote,
            Kind::Code(_) => Role::Code,
            Kind::Table(_) => Role::Table,
            Kind::Row => Role::Row,
            Kind::Cell => Role::Cell,
            Kind::Rule => Role::Splitter,
        };
        if cell.is_some_and(|(_, _, header, _)| header) {
            role = Role::ColumnHeader;
        }
        let mut content = v_flex()
            .id(block.key)
            .role(role)
            .min_w_0()
            .relative()
            .flex_none();
        let children: Vec<u64> = block.children.iter().map(|child| child.key).collect();
        let mut extras = Vec::new();
        let mut code_button = None;
        let colors = cx.theme().colors();
        match &block.kind {
            Kind::List(_) if in_item => {
                content = content.ml(-Space::S4.rems(cx));
            }
            Kind::Quote => {
                let index = counts.quote;
                counts.quote += 1;
                content = content
                    .debug_selector(move || format!("markdown-quote-{index}"))
                    .border_l_2()
                    .border_color(colors.border)
                    .pl(Space::S12.rems(cx));
            }
            Kind::Item => {
                let index = counts.item;
                counts.item += 1;
                content = content.debug_selector(move || format!("markdown-list-item-{index}"));
                let marker = if let Some(checked) = block.task {
                    let task = counts.task;
                    counts.task += 1;
                    let key = synthetic(NodeId(block.key), "task").0;
                    let palette = crate::forced_colors::active_palette(cx);
                    let forced = palette.is_some();
                    let background = if checked {
                        colors.element_selected
                    } else {
                        colors.element_background
                    };
                    let border = palette
                        .map(|p| Hsla::from(p.button_text))
                        .unwrap_or(colors.border);
                    let tint = palette
                        .filter(|_| checked)
                        .map(|p| Hsla::from(p.highlight_text))
                        .unwrap_or(colors.icon);
                    let checkbox =
                        h_flex()
                            .size(Space::S16.rems(cx))
                            .flex_none()
                            .justify_center()
                            .rounded_sm()
                            .relative()
                            .when(!forced, |element| {
                                element.border_1().border_color(colors.border)
                            })
                            .when(forced, |element| {
                                element.child(
                                    canvas(
                                        |_, _, _| (),
                                        move |bounds, (), window, cx| {
                                            let radius =
                                                Space::S2.rems(cx).to_pixels(window.rem_size());
                                            window.paint_quad(quad(
                                                bounds,
                                                Corners::all(radius),
                                                background,
                                                px(1.), // ui-rules: 1 px checkbox outline
                                                border,
                                                BorderStyle::Solid,
                                            ));
                                        },
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                            })
                            .when(forced, |element| element.text_color(tint))
                            .bg(background)
                            .children(checked.then(|| {
                                Icon::new(IconName::Check).size(IconSize::Small).tint(tint)
                            }));
                    extras.push((key, task, checked));
                    selector(div(), format!("markdown-task-{task}"))
                        .child(checkbox)
                        .into_any_element()
                } else {
                    let marker = if let Some((position, _, Some(start))) = item {
                        format!("{}.", start + position as u64)
                    } else {
                        ["•", "◦", "▪"][depth.saturating_sub(1).min(2)].to_owned()
                    };
                    selector(div(), format!("markdown-list-marker-{index}"))
                        .child(Label::new(marker))
                        .into_any_element()
                };
                let marker_width = item
                    .and_then(|(position, _, start)| {
                        start.map(|start| format!("{}.", start + position as u64))
                    })
                    .map_or(Space::S16.rems(cx), |marker| {
                        LabelSize::Default.rems() * marker.chars().count() as f32
                    });
                content = content.pl(marker_width + Space::S4.rems(cx)).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(marker_width)
                        .child(marker),
                );
                for (index, child) in block.children.iter().enumerate() {
                    let element = rendered.remove(&child.key).unwrap();
                    if index > 0 && !matches!(child.kind, Kind::List(_)) {
                        content = content.child(div().mt(Space::S8.rems(cx)).child(element));
                    } else {
                        content = content.child(element);
                    }
                }
            }
            Kind::Code(language) => {
                let index = counts.code;
                counts.code += 1;
                let key = block.key;
                let weak = cx.weak_entity();
                content = content
                    .debug_selector(move || format!("markdown-code-{index}"))
                    .border_1()
                    .border_color(colors.border_variant)
                    .bg(colors.editor_background)
                    .p(Space::S8.rems(cx))
                    .child(
                        canvas(
                            {
                                let state = self.state.clone();
                                move |rect, _, _| {
                                    state.borrow_mut().entry(key).or_default().bounds = Some(rect);
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .on_hover(move |hover, _, cx| {
                        // Fails only when the view or window has gone.
                        weak.update(cx, |this, cx| {
                            if let Some(entry) = this.state.borrow_mut().get_mut(&key) {
                                entry.hovered = *hover;
                            }
                            cx.notify();
                        })
                        .ok();
                    });
                if !language.is_empty() {
                    content = content.child(
                        selector(div(), format!("markdown-code-lang-{index}"))
                            .child(Label::caption(language.clone())),
                    );
                }
                if let Some(leaf) = &block.leaf {
                    let text_element = TextElement {
                        leaf: leaf.clone(),
                        entity: cx.entity(),
                        muted: leaf.muted,
                        header: false,
                        align: Alignment::Left,
                        first_link: counts.link,
                        #[cfg(any(test, feature = "test-support"))]
                        count: self.laid_out.clone(),
                    };
                    let layout = text_element.shape(Pixels::MAX, window, cx);
                    let width = (0..layout.row_count())
                        .map(|row| layout.row_width(row))
                        .fold(Pixels::ZERO, Pixels::max);
                    let (scroll, focus, hovered) = {
                        let state = self.state.borrow();
                        let entry = &state[&key];
                        (
                            entry.scroll.clone().unwrap(),
                            entry.copy_focus.clone().unwrap(),
                            entry.hovered,
                        )
                    };
                    content = content.child(
                        crate::ScrollArea::new(("markdown-code-scroll", key), &scroll)
                            .axes(crate::ScrollAxes::Horizontal)
                            .w_full()
                            .min_w_0()
                            .h(layout.content_height())
                            .child(
                                selector(div(), format!("markdown-code-content-{index}"))
                                    .w(width)
                                    .flex_none()
                                    .child(self.leaf(leaf.clone(), depth, cell, counts, cx)),
                            ),
                    );
                    let text = leaf.value.clone();
                    let label = copy_code_label(cx);
                    // Keep a tab stop mounted while the pointer utility is hidden.
                    let visible = hovered || focus.is_focused(window);
                    let mut target = div()
                        .id(("markdown-copy-target", key))
                        .absolute()
                        .right_0()
                        .top_0()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
                    if visible {
                        target =
                            target.debug_selector(move || format!("markdown-code-copy-{index}"));
                    }
                    target =
                        target
                            .opacity(if visible { 1. } else { 0. })
                            .child(RenderOnce::render(
                                IconButton::new(("markdown-copy", key), IconName::Copy)
                                    .aria_label(label.clone())
                                    .tooltip(Tooltip::text(label))
                                    .with_focus_handle(focus)
                                    .on_click(move |window, cx| {
                                        copy_to_clipboard(
                                            &text,
                                            "code",
                                            if window.last_input_was_keyboard() {
                                                "key"
                                            } else {
                                                "click"
                                            },
                                            None,
                                            cx,
                                        )
                                    }),
                                window,
                                cx,
                            ));
                    let copy_key = synthetic(NodeId(key), "copy").0;
                    content = content.child(target);
                    code_button = Some(copy_key);
                }
            }
            Kind::Table(_) => {
                let index = counts.table;
                counts.table += 1;
                content = content
                    .debug_selector(move || format!("markdown-table-{index}"))
                    .w_full();
                let mut grid = selector(v_flex(), format!("markdown-table-grid-{index}"))
                    .min_w_full()
                    .w(widths[&block.key].0)
                    .flex_none();
                for (row, child) in block.children.iter().enumerate() {
                    let mut row_element = h_flex().id(child.key).role(Role::Row).items_stretch();
                    for cell_block in &child.children {
                        row_element = row_element.child(rendered.remove(&cell_block.key).unwrap());
                    }
                    let keys: Vec<_> = child.children.iter().map(|child| child.key).collect();
                    let state = self.state.clone();
                    let key = child.key;
                    grid = grid.child(
                        produce(row_element, move |id, node, _, _| {
                            let children: Vec<_> = {
                                let mut state = state.borrow_mut();
                                state.entry(key).or_default().id = Some(id);
                                keys.iter().filter_map(|key| state.get(key)?.id).collect()
                            };
                            node.set_row_index(row);
                            node.set_children(children);
                            Vec::new()
                        })
                        .with_explicit_child_order(),
                    );
                }
                let scroll = self.state.borrow()[&block.key].scroll.clone().unwrap();
                content = content.child(
                    crate::ScrollArea::new(("markdown-table-scroll", block.key), &scroll)
                        .axes(crate::ScrollAxes::Horizontal)
                        .w_full()
                        .min_w_0()
                        .h_auto()
                        .child(grid),
                );
            }
            Kind::Cell => {
                let (row, column, header, alignment) = cell.unwrap();
                content = content
                    .debug_selector(move || format!("markdown-cell-{row}-{column}"))
                    .w(widths[&block.key].0)
                    .flex_none()
                    .border_l_1()
                    .border_t_1()
                    .border_color(colors.border_variant)
                    .p(Space::S8.rems(cx));
                if column + 1 == widths[&block.key].2 {
                    content = content.border_r_1();
                }
                if row + 1 == widths[&block.key].1 {
                    content = content.border_b_1();
                }
                if header {
                    content = content.bg(colors.surface_background);
                }
                content = match alignment {
                    Alignment::Center => content.items_center(),
                    Alignment::Right => content.items_end(),
                    _ => content.items_start(),
                };
            }
            Kind::Rule => {
                content = content
                    .debug_selector({
                        let index = counts.rule;
                        counts.rule += 1;
                        move || format!("markdown-break-{index}")
                    })
                    .child(Divider::horizontal());
            }
            _ => {}
        }
        if !matches!(block.kind, Kind::Item | Kind::Code(_) | Kind::Table(_)) {
            if let Some(leaf) = &block.leaf {
                content = content.child(self.leaf(leaf.clone(), depth, cell, counts, cx));
            }
            for (index, child) in block.children.iter().enumerate() {
                let mut wrapper = div();
                if matches!(child.kind, Kind::Heading(_)) {
                    wrapper = wrapper.mt(Space::S16.rems(cx));
                } else if index > 0 && !matches!(block.kind, Kind::List(_)) {
                    wrapper = wrapper.mt(Space::S8.rems(cx));
                }
                let element = rendered.remove(&child.key).unwrap();
                content = if matches!(block.kind, Kind::List(_)) {
                    content.child(element)
                } else {
                    content.child(wrapper.child(element))
                };
            }
        }
        let state = self.state.clone();
        let key = block.key;
        let leaf = block.leaf.clone();
        let kind = block.kind.clone();
        let count = block.children.len();
        // Physical semantic elements keep GPUI's native tree and the producer's
        // recorded payload identical; only text runs and utility nodes are synthetic.
        produce(content, move |id, node, window, _| {
            let mut nodes = Vec::new();
            let mut child_ids = Vec::new();
            if let Some(leaf) = &leaf
                && let Some((runs, _)) = leaf.runs.borrow_mut().nodes(|key| synthetic(id, key))
            {
                child_ids.extend(runs.iter().map(|(id, _)| *id));
                nodes.extend(runs);
            }
            {
                let mut state = state.borrow_mut();
                state.entry(key).or_default().id = Some(id);
                if let Some(leaf) = &leaf {
                    for index in 0..leaf.links.len() {
                        let key = synthetic(NodeId(leaf.key), ("link", index)).0;
                        child_ids.extend(state.get(&key).and_then(|entry| entry.id));
                    }
                }
                child_ids.extend(children.iter().filter_map(|key| state.get(key)?.id));
            }
            for (key, _, checked) in &extras {
                let task_id = synthetic(id, key);
                let mut task = Node::new(Role::CheckBox);
                task.set_read_only();
                task.set_toggled(if *checked {
                    Toggled::True
                } else {
                    Toggled::False
                });
                child_ids.insert(0, task_id);
                nodes.push((task_id, task));
            }
            if let Some(copy_key) = code_button {
                let copy_id =
                    window.with_global_id(("markdown-copy-target", key).into(), |_, window| {
                        window.with_global_id(("markdown-copy", key).into(), |id, _| {
                            crate::a11y_producer::node_id(Some(id))
                        })
                    });
                state.borrow_mut().entry(copy_key).or_default().id = Some(copy_id);
                child_ids.push(copy_id);
            }
            match &kind {
                Kind::Heading(level) => node.set_level(*level),
                Kind::List(_) => node.set_size_of_set(count),
                Kind::Item => {
                    if let Some((position, size, _)) = item {
                        node.set_position_in_set(position);
                        node.set_size_of_set(size);
                    }
                }
                Kind::Table(columns) => {
                    node.set_row_count(count);
                    node.set_column_count(columns.len());
                }
                Kind::Cell => {
                    if let Some((row, column, _, _)) = cell {
                        node.set_row_index(row);
                        node.set_column_index(column);
                    }
                }
                _ => {}
            }
            node.set_children(child_ids);
            nodes
        })
        .with_explicit_child_order()
        .into_any_element()
    }

    fn leaf(
        &self,
        leaf: Rc<Leaf>,
        _depth: usize,
        cell: Option<(usize, usize, bool, Alignment)>,
        counts: &mut Counts,
        cx: &Context<Self>,
    ) -> AnyElement {
        let muted = leaf.muted;
        let first_link = counts.link;
        counts.link += leaf.links.len();
        TextElement {
            leaf,
            entity: cx.entity(),
            muted,
            header: cell.is_some_and(|(_, _, header, _)| header),
            align: cell.map_or(Alignment::Left, |(_, _, _, align)| align),
            first_link,
            #[cfg(any(test, feature = "test-support"))]
            count: self.laid_out.clone(),
        }
        .into_any_element()
    }
}

struct TextElement {
    leaf: Rc<Leaf>,
    entity: Entity<Markdown>,
    muted: bool,
    header: bool,
    align: Alignment,
    first_link: usize,
    #[cfg(any(test, feature = "test-support"))]
    count: Rc<Cell<usize>>,
}
type MeasuredTextLayout = Rc<RefCell<Option<Rc<Layout>>>>;
impl TextElement {
    fn shape(&self, width: Pixels, window: &Window, cx: &App) -> Rc<Layout> {
        let font_size = match self.leaf.heading {
            1 => HeadlineSize::Large.rems(),
            2 => HeadlineSize::Medium.rems(),
            3 => HeadlineSize::Small.rems(),
            4 => HeadlineSize::XSmall.rems(),
            _ => LabelSize::Default.rems(),
        }
        .to_pixels(crate::ui_font_size(cx));
        let key = LayoutKey {
            revision: self.leaf.key,
            width: if self.leaf.code { Pixels::MAX } else { width },
            font: crate::ui_font(cx),
            font_size,
            line_height: (font_size * 1.4).ceil(),
            color: if self.muted || self.leaf.heading == 6 {
                TextColor::Muted
            } else {
                TextColor::Default
            }
            .hsla(cx),
            marked: None,
        };
        let style = model::RunStyle {
            code_font: crate::code_font(cx),
            accent: cx.theme().colors().text_accent,
            code_background: cx.theme().colors().element_background,
            muted: cx.theme().colors().text_muted,
            appearance: cx.theme().appearance(),
        };
        if self.leaf.style.borrow().as_ref() != Some(&style) {
            self.leaf.cache.borrow_mut().clear();
            *self.leaf.style.borrow_mut() = Some(style);
        }
        let cached = self.leaf.cache.borrow().iter().position(|layout| {
            let mut compatible = layout.key.clone();
            compatible.width = key.width;
            // A content-sized parent can grow when another leaf grows. An
            // unwrapped layout that still fits has exactly the same rows.
            layout.key == key
                || (compatible == key
                    && layout.row_count() == layout.line_count()
                    && (0..layout.row_count()).all(|row| layout.row_width(row) <= width))
        });
        if let Some(index) = cached {
            let mut cache = self.leaf.cache.borrow_mut();
            let layout = cache.remove(index);
            cache.push(layout.clone());
            return layout;
        }
        #[cfg(any(test, feature = "test-support"))]
        self.count.set(self.count.get() + 1);
        let mut runs = self.leaf.content.runs(cx);
        for run in &mut runs {
            if self.leaf.heading > 0 || self.header {
                run.font.weight = FontWeight::BOLD;
            }
            if self.leaf.code {
                run.background_color = None;
            }
        }
        let layout = Rc::new(
            Layout::shape_runs(self.leaf.content.plain_text(), &runs, key, window)
                .expect("Markdown spans cover their text"),
        );
        let mut cache = self.leaf.cache.borrow_mut();
        if cache.len() >= 4 {
            let oldest = cache
                .iter()
                .position(|old| old.key.width != Pixels::MAX)
                .unwrap_or(0);
            cache.remove(oldest);
        }
        cache.push(layout.clone());
        layout
    }
}
impl Element for TextElement {
    type RequestLayoutState = MeasuredTextLayout;
    type PrepaintState = (Rc<Layout>, AnyElement);
    fn id(&self) -> Option<ElementId> {
        Some("markdown-text".into())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let leaf = self.leaf.clone();
        let entity = self.entity.clone();
        let muted = self.muted;
        let header = self.header;
        let align = self.align;
        #[cfg(any(test, feature = "test-support"))]
        let count = self.count.clone();
        let measured = MeasuredTextLayout::default();
        let last_measured = measured.clone();
        let mut style = Style::default();
        style.min_size.width = Pixels::ZERO.into();
        let layout = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = leaf.final_width.get().unwrap_or_else(|| {
                known.width.unwrap_or(match available.width {
                    AvailableSpace::Definite(width) => width,
                    _ => Pixels::MAX,
                })
            });
            let this = TextElement {
                leaf: leaf.clone(),
                entity: entity.clone(),
                muted,
                header,
                align,
                first_link: 0,
                #[cfg(any(test, feature = "test-support"))]
                count: count.clone(),
            };
            let layout = this.shape(width, window, cx);
            *last_measured.borrow_mut() = Some(layout.clone());
            let natural = (0..layout.row_count())
                .map(|row| layout.row_width(row))
                .fold(Pixels::ZERO, Pixels::max);
            size(
                if leaf.code {
                    natural
                } else if layout.row_count() > layout.line_count() {
                    width
                } else {
                    natural.min(width)
                },
                layout.content_height(),
            )
        });
        (layout, measured)
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        measured: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let layout = measured
            .borrow()
            .clone()
            .unwrap_or_else(|| self.shape(bounds.size.width, window, cx));
        self.leaf.align.set(match self.align {
            Alignment::Center => TextAlign::Center,
            Alignment::Right => TextAlign::Right,
            _ => TextAlign::Left,
        });
        *self.leaf.frame.borrow_mut() = Some((bounds, layout.clone()));
        self.leaf.clip.set(Some(window.content_mask().bounds));
        self.leaf.runs.borrow_mut().set_source(
            layout.clone(),
            self.leaf.value.clone(),
            self.leaf.key,
            layout.row_count(),
        );
        let mut overlay = div().relative().w(bounds.size.width).h(bounds.size.height);
        for (index, link) in self.leaf.links.iter().enumerate() {
            let focus = self.leaf.focus.borrow()[index].clone();
            for (fragment, rect) in self
                .leaf
                .fragments(link.range.clone(), false, false)
                .iter()
                .enumerate()
            {
                let row = (((rect.top() - bounds.top()) / layout.line_height()).max(0.) as usize)
                    .min(layout.row_count().saturating_sub(1));
                let clickable = layout.row_is_forward(row);
                let rect = rect.intersect(&window.content_mask().bounds);
                if fragment != 0
                    && (rect.size.width <= Pixels::ZERO || rect.size.height <= Pixels::ZERO)
                {
                    continue;
                }
                let selector = self.first_link + index;
                let target = div()
                    .id(SharedString::from(format!(
                        "markdown-link-{index}-{fragment}"
                    )))
                    .absolute()
                    .left(rect.left() - bounds.left())
                    .top(rect.top() - bounds.top())
                    .w(rect.size.width)
                    .h(rect.size.height)
                    .when(clickable, |target| style_link(target, &link.url, cx))
                    .debug_selector(move || format!("markdown-link-{selector}"));
                let weak = self.entity.downgrade();
                let key = self.leaf.key;
                if fragment != 0 {
                    overlay = overlay.child(target);
                    continue;
                }
                let activate = move |via, window: &mut Window, cx: &mut App| {
                    // Fails only when the view or window has gone.
                    weak.update(cx, |this, cx| {
                        if let Some(leaf) = this.leaves.iter().position(|leaf| leaf.key == key) {
                            this.open_link(leaf, index, via, window, cx);
                        }
                    })
                    .ok();
                };
                let key_activate = activate.clone();
                let focus_action = focus.clone();
                let mut target = target.role(Role::Link).track_focus(&focus)
                    .on_click(move |event, window, cx| {
                        if matches!(event, ClickEvent::Keyboard(key) if key.button == KeyboardButton::Enter) { key_activate("key", window, cx); }
                    })
                    .on_a11y_action(Action::Click, move |_, window, cx| activate("a11y", window, cx))
                    .on_a11y_action(Action::Focus, move |_, window, cx| focus_action.focus(window, cx));
                if focus.is_focused(window) && window.last_input_was_keyboard() {
                    target = target.child(crate::control_shell::control_row_focus_ring(cx));
                }
                let state = self.entity.read(cx).state.clone();
                let link_key = synthetic(NodeId(self.leaf.key), ("link", index)).0;
                let url = link.url.clone();
                let label = link.label.clone();
                overlay = overlay.child(
                    produce(target, move |id, node, _, _| {
                        state.borrow_mut().entry(link_key).or_default().id = Some(id);
                        node.set_label(label.as_str());
                        node.set_url(url.as_str());
                        node.add_action(Action::Click);
                        node.add_action(Action::Focus);
                        Vec::new()
                    })
                    .with_explicit_child_order(),
                );
            }
        }
        let mut overlay = overlay.into_any_element();
        overlay.layout_as_root(bounds.size.into(), window, cx);
        overlay.prepaint_at(bounds.origin, window, cx);
        (layout, overlay)
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        (layout, overlay): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let selection = self.entity.read(cx).selection.selection();
        let start = selection
            .start
            .saturating_sub(self.leaf.start)
            .min(self.leaf.content.plain_text().len());
        let end = selection
            .end
            .saturating_sub(self.leaf.start)
            .min(self.leaf.content.plain_text().len());
        let align = match self.align {
            Alignment::Center => TextAlign::Center,
            Alignment::Right => TextAlign::Right,
            _ => TextAlign::Left,
        };
        for (line, row) in layout.lines_in(0..layout.row_count()) {
            let origin = layout.row_origin(bounds.origin, row);
            // A failed line is painted again with the next frame.
            line.paint_background(
                origin,
                layout.line_height(),
                align,
                Some(bounds),
                window,
                cx,
            )
            .ok();
        }
        if start < end {
            let focused =
                crate::text_input::selection_has_focus(&self.entity.read(cx).focus, window, cx);
            let color = crate::text_input::selection_color(focused, cx);
            for fragment in self.leaf.fragments(start..end, true, false) {
                window.paint_quad(fill(fragment, color));
            }
        }
        for (line, row) in layout.lines_in(0..layout.row_count()) {
            let origin = layout.row_origin(bounds.origin, row);
            // A failed line is painted again with the next frame.
            line.paint(
                origin,
                layout.line_height(),
                align,
                Some(bounds),
                window,
                cx,
            )
            .ok();
        }
        overlay.paint(window, cx);
    }
}
