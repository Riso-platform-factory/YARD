use super::{
    LinkA11y, OnLink, RichText, RichTextLink, activate, moved_past, node_id, style_link,
    write_link_node,
};
#[cfg(any(test, feature = "test-support"))]
use crate::text_area::RunInfo;
use crate::{
    Menu, Space,
    menu::{attach_context_menu, menu_contains_point},
    text::CARET_WIDTH,
    text_area::{
        Affinity,
        actions::*,
        layout::{Layout, LayoutKey, Motion},
        runs::A11yRuns,
    },
    text_input::editing::{Boundaries, Selection},
    theming::rich_text_keys::{ClearSelection, KEY_CONTEXT},
};
#[cfg(any(test, feature = "test-support"))]
use gpui::accesskit::{Node, TreeId, TreeInfo, TreeUpdate};
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ClickEvent, ContentMask, Context, CursorStyle,
    DispatchPhase, Div, Element, ElementId, Entity, FocusHandle, Focusable, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, KeyboardButton, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render,
    SharedString, Stateful, StatefulInteractiveElement, Style, Styled, TextAlign, Window,
    accesskit::{Action, ActionData, NodeId, Role, TextSelection},
    div, fill,
    prelude::FluentBuilder,
    relative, size,
};
#[cfg(any(test, feature = "test-support"))]
use std::hash::{DefaultHasher, Hash, Hasher};
use std::{cell::RefCell, ops::Range, rc::Rc};

type ExtendMenu = Box<dyn Fn(Menu, &mut Window, &mut App) -> Menu>;
pub(crate) type OnCopy = Rc<dyn Fn(&str, &mut App)>;

struct Press {
    start: Point<Pixels>,
    link: Option<usize>,
}

struct LinkFragment {
    bounds: Bounds<Pixels>,
    pointer: bool,
}

struct VisibleLink {
    index: usize,
    id: NodeId,
    label: SharedString,
    fragments: Vec<LinkFragment>,
}

struct Frame {
    #[cfg(any(test, feature = "test-support"))]
    id: NodeId,
    bounds: Bounds<Pixels>,
    layout: Rc<Layout>,
    links: Vec<VisibleLink>,
}

impl Frame {
    fn link_at(&self, point: Point<Pixels>) -> Option<usize> {
        self.links
            .iter()
            .find(|link| {
                link.fragments.iter().any(|fragment| {
                    fragment.pointer
                        && point.y < fragment.bounds.bottom()
                        && fragment.bounds.contains(&point)
                })
            })
            .map(|link| link.index)
    }

    fn hit(&self, position: Point<Pixels>, text: &str) -> (usize, Affinity) {
        self.layout
            .hit(self.bounds.origin, position, &Boundaries::new(text))
    }

    fn fragments(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        self.layout.fragments(
            self.bounds.origin,
            range,
            0..self.layout.row_count(),
            usize::MAX,
            true,
        )
    }

    fn caret(&self, cursor: usize, affinity: Affinity) -> Bounds<Pixels> {
        let row = self.layout.row_of(cursor, affinity);
        let mut origin = self.layout.row_origin(self.bounds.origin, row);
        origin.x += self.layout.x_in_row(row, cursor);
        Bounds::new(origin, size(CARET_WIDTH, self.layout.line_height()))
    }
}

/// Read-only styled text that can be selected and copied.
pub struct SelectableRichText {
    content: Rc<RichText>,
    value: SharedString,
    label: Option<SharedString>,
    on_link: Option<OnLink>,
    on_copy: Option<OnCopy>,
    focus: FocusHandle,
    links: Vec<RichTextLink>,
    link_focus: Vec<FocusHandle>,
    selection: Selection,
    preferred_x: Option<Pixels>,
    press: Option<Press>,
    menu_enabled: bool,
    menu_extensions: Vec<ExtendMenu>,
    revision: u64,
    frame: Option<Rc<Frame>>,
    a11y: Rc<RefCell<A11yRuns>>,
}

impl SelectableRichText {
    pub fn new(content: RichText, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let value = SharedString::new(content.plain_text());
        let links = content.links(value.len());
        let link_focus = links
            .iter()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        Self {
            content: Rc::new(content),
            value,
            label: None,
            on_link: None,
            on_copy: None,
            focus: cx.focus_handle().tab_stop(true),
            links,
            link_focus,
            selection: Selection::default(),
            preferred_x: None,
            press: None,
            menu_enabled: true,
            menu_extensions: Vec::new(),
            revision: 0,
            frame: None,
            a11y: Rc::default(),
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn on_link(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_link = Some(Rc::new(handler));
        self
    }

    /// Calls a handler with the text just written to the clipboard by Copy or Copy Link.
    pub fn on_copy(mut self, handler: impl Fn(&str, &mut App) + 'static) -> Self {
        self.on_copy = Some(Rc::new(handler));
        self
    }

    pub fn context_menu(mut self, enabled: bool) -> Self {
        self.menu_enabled = enabled;
        self
    }

    pub fn extend_context_menu(
        mut self,
        build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> Self {
        self.menu_extensions.push(Box::new(build));
        self
    }

    pub fn plain_text(&self) -> &str {
        &self.value
    }

    /// Replaces the document and clears the selection.
    pub fn set_content(&mut self, content: RichText, cx: &mut Context<Self>) {
        self.value = SharedString::new(content.plain_text());
        self.links = content.links(self.value.len());
        self.link_focus
            .resize_with(self.links.len(), || cx.focus_handle().tab_stop(true));
        self.content = Rc::new(content);
        self.selection = Selection::default();
        self.preferred_x = None;
        self.press = None;
        self.revision += 1;
        self.frame = None;
        cx.notify();
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.selection()
    }

    pub fn selection_reversed(&self) -> bool {
        self.selection.reversed()
    }

    fn affinity(&self) -> Affinity {
        if self.selection.upstream() {
            Affinity::Upstream
        } else {
            Affinity::Downstream
        }
    }

    fn set_affinity(&mut self, affinity: Affinity) {
        self.selection.set_upstream(affinity == Affinity::Upstream);
    }

    fn sync_a11y_selection(&self, a11y: &mut A11yRuns) {
        a11y.set_selection(
            self.selection.anchor(),
            self.selection.cursor(),
            self.affinity(),
        );
    }

    fn selection_changed(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_a11y_selection(&mut self.a11y.borrow_mut());
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selection().is_empty() {
            self.selection.move_to(self.selection.cursor());
            self.preferred_x = None;
            self.selection_changed(window, cx);
        }
    }

    fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selection.select(0..self.value.len());
        self.preferred_x = None;
        self.set_affinity(Affinity::Upstream);
        self.selection_changed(window, cx);
    }

    fn extend(&mut self, motion: Motion, window: &mut Window, cx: &mut Context<Self>) {
        if !motion.is_vertical() {
            self.preferred_x = None;
        }
        let affinity = self.affinity();
        let text = Boundaries::new(&self.value);
        let Some((offset, affinity)) = motion.target(
            &text,
            self.frame.as_ref().map(|frame| frame.layout.as_ref()),
            (self.selection.cursor(), affinity),
            &mut self.preferred_x,
            1,
        ) else {
            return;
        };
        let offset = text.grapheme_boundary(offset);
        if let Some(anchor) = motion.selection_anchor(self.selection()) {
            self.selection.move_to(anchor);
        }
        self.selection.select_to(offset);
        self.set_affinity(affinity);
        self.selection_changed(window, cx);
    }

    fn copy(&self, via: &'static str, cx: &mut App) {
        let selection = self.selection();
        if !selection.is_empty() {
            copy_to_clipboard(
                &self.value[selection],
                "selection",
                via,
                self.on_copy.as_ref(),
                cx,
            );
        }
    }

    fn link_action(&self, index: usize) -> LinkA11y {
        LinkA11y {
            url: self.links[index].url.clone(),
            focus: self.link_focus[index].clone(),
            handler: self
                .on_link
                .clone()
                .or_else(|| self.content.on_link.clone()),
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(target_os = "macos") && self.menu_enabled && event.modifiers.control {
            return;
        }
        let Some(frame) = &self.frame else { return };
        window.focus(&self.focus, cx);
        let (offset, affinity) = frame.hit(event.position, &self.value);
        let link = if event.modifiers.shift || event.click_count != 1 {
            None
        } else {
            frame.link_at(event.position)
        };
        self.press = Some(Press {
            start: event.position,
            link,
        });
        self.preferred_x = None;
        if event.modifiers.shift {
            self.selection.select_to(offset);
        } else {
            self.selection.begin(
                offset,
                event.click_count,
                || {
                    frame
                        .layout
                        .word_range(&Boundaries::new(&self.value), offset)
                },
                || frame.layout.line_range(offset),
            );
        }
        self.set_affinity(affinity);
        self.selection_changed(window, cx);
    }

    fn drag(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let (Some(press), Some(frame)) = (&mut self.press, &self.frame) else {
            return;
        };
        if press.link.is_some() {
            if !moved_past(press.start, event.position, Space::S4.px(window, cx)) {
                return;
            }
            press.link = None;
        }
        tracing::trace!("selecting rich text by pointer");
        let (offset, affinity) = frame.hit(event.position, &self.value);
        if offset != self.selection.cursor() || affinity != self.affinity() {
            self.selection.extend(
                offset,
                || {
                    frame
                        .layout
                        .word_range(&Boundaries::new(&self.value), offset)
                },
                || frame.layout.line_range(offset),
            );
            self.set_affinity(affinity);
            self.selection_changed(window, cx);
        }
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Press {
            start,
            link: Some(index),
        }) = self.press.take()
        else {
            return;
        };
        if self
            .frame
            .as_ref()
            .and_then(|frame| frame.link_at(event.position))
            == Some(index)
            && !moved_past(start, event.position, Space::S4.px(window, cx))
        {
            let action = self.link_action(index);
            activate(&action.url, "click", action.handler.as_ref(), window, cx);
        }
    }

    fn menu(
        &mut self,
        position: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Menu, Option<Bounds<Pixels>>)> {
        let frame = self.frame.clone()?;
        let link = if let Some(position) = position {
            let inside_selection = !self.selection().is_empty()
                && frame
                    .fragments(self.selection())
                    .iter()
                    .any(|fragment| fragment.contains(&position));
            if !inside_selection {
                let (offset, affinity) = frame.hit(position, &self.value);
                self.selection.move_to(offset);
                self.preferred_x = None;
                self.set_affinity(affinity);
                self.selection_changed(window, cx);
            }
            window.focus(&self.focus, cx);
            frame.link_at(position)
        } else {
            frame
                .links
                .iter()
                .find(|link| self.link_focus[link.index].is_focused(window))
                .map(|link| link.index)
        };
        let origin = window
            .focused(cx)
            .filter(|_| self.focus.contains_focused(window, cx));
        let focus = self.focus.clone();
        let selection = self.selection();
        let mut menu = selection_context_menu(
            "rich-text-context-menu",
            focus.clone(),
            selection.is_empty(),
            self.value.is_empty(),
            link.map(|index| self.links[index].url.clone()),
            self.on_copy.clone(),
            cx,
        );
        for extend in &self.menu_extensions {
            menu = extend(menu, window, cx);
        }
        menu.text_origin = Some(origin.unwrap_or(focus));
        let anchor = link
            .and_then(|index| frame.links.iter().find(|link| link.index == index))
            .and_then(|link| link.fragments.first().map(|fragment| fragment.bounds))
            .or_else(|| Some(frame.caret(self.selection.cursor(), self.affinity())));
        Some((menu, anchor))
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn visual_rows(&self) -> Vec<Range<usize>> {
        self.frame
            .as_ref()
            .map_or_else(Vec::new, |frame| frame.layout.rows().collect())
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn bounds_for_bytes(&mut self, range: Range<usize>, _: &Window) -> Vec<Bounds<Pixels>> {
        let Some(frame) = &self.frame else {
            return Vec::new();
        };
        if range.is_empty() {
            let affinity = if range.start == self.selection.cursor() {
                self.affinity()
            } else {
                Affinity::Downstream
            };
            vec![frame.caret(range.start.min(self.value.len()), affinity)]
        } else {
            frame.fragments(range)
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn a11y_runs(&mut self, _: &Window) -> Vec<RunInfo> {
        if self.frame.is_none() {
            return Vec::new();
        }
        self.a11y
            .borrow_mut()
            .runs()
            .map_or_else(Vec::new, |runs| runs.as_ref().clone())
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn a11y_tree_update(&mut self, window: &Window) -> TreeUpdate {
        let root = self.frame.as_ref().map_or(NodeId(1), |frame| frame.id);
        let bounds = self
            .frame
            .as_ref()
            .map_or_else(Bounds::default, |frame| frame.bounds);
        let mut document = Node::new(Role::Document);
        set_node_bounds(&mut document, bounds, window);
        document.set_read_only();
        if let Some(label) = &self.label {
            document.set_label(label.as_str());
        }
        document.add_action(Action::SetTextSelection);
        if self.menu_enabled {
            document.add_action(Action::ShowContextMenu);
        }
        let mut nodes = vec![(root, document)];
        let mut focus = root;
        if let Some(frame) = &self.frame {
            if let Some((runs, selection)) = self.a11y.borrow_mut().nodes(|key| {
                let mut hash = DefaultHasher::new();
                root.0.hash(&mut hash);
                (self.revision, key).hash(&mut hash);
                NodeId(hash.finish())
            }) {
                nodes[0]
                    .1
                    .set_children(runs.iter().map(|(id, _)| *id).collect::<Vec<_>>());
                if let Some(selection) = selection {
                    nodes[0].1.set_text_selection(selection);
                }
                nodes.extend(runs);
            }
            for link in &frame.links {
                let a11y = self.link_action(link.index);
                let mut node = Node::new(Role::Link);
                write_link_node(&mut node, &link.label, &a11y.url);
                set_node_bounds(&mut node, link.fragments[0].bounds, window);
                if a11y.focus.is_focused(window) {
                    focus = link.id;
                }
                nodes[0].1.push_child(link.id);
                nodes.push((link.id, node));
            }
        }
        TreeUpdate {
            nodes,
            tree: Some(TreeInfo::new(root)),
            tree_id: TreeId::ROOT,
            focus,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn set_a11y_selection_by_id(
        &mut self,
        selection: TextSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.apply_a11y_selection_by_id(selection, window, cx)
    }

    fn apply_a11y_selection_by_id(
        &mut self,
        selection: TextSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let _group = tracing::info_span!("rich-text-a11y-selection").entered();
        let resolve = || {
            if self.frame.is_none() {
                return Err("no current layout");
            }
            let mut runs = self.a11y.borrow_mut();
            let anchor = runs.published_run(selection.anchor.node)?;
            let focus = runs.published_run(selection.focus.node)?;
            runs.resolve((anchor, selection.anchor.character_index))
                .zip(runs.resolve((focus, selection.focus.character_index)))
                .ok_or("unknown text run position")
        };
        let ((anchor, _), (focus, affinity)) = match resolve() {
            Ok(points) => points,
            Err(reason) => {
                tracing::info!(reason, "rich text selection refused");
                return false;
            }
        };
        self.selection.move_to(anchor);
        self.selection.select_to(focus);
        self.set_affinity(affinity);
        self.preferred_x = None;
        self.selection_changed(window, cx);
        true
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn dispatch_a11y_link_action(
        &self,
        node: NodeId,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.visible_link_action(node)
            .is_some_and(|link| link.dispatch(action, window, cx))
    }

    fn visible_link_action(&self, node: NodeId) -> Option<LinkA11y> {
        let link = self
            .frame
            .as_ref()?
            .links
            .iter()
            .find(|link| link.id == node)?;
        Some(self.link_action(link.index))
    }

    fn overlay(&self, frame: &Frame, window: &Window, cx: &Context<Self>) -> Stateful<Div> {
        macro_rules! motions {
            ($element:expr, $($action:ty => $motion:ident),+ $(,)?) => {
                $element$(.on_action(cx.listener(|this, _: &$action, window, cx| {
                    this.extend(Motion::$motion, window, cx);
                })))+
            };
        }
        let mut overlay = div()
            .id("selectable-rich-text-document")
            .w(frame.bounds.size.width)
            .h(frame.bounds.size.height)
            .relative()
            .role(Role::Document)
            .when_some(self.label.clone(), |element, label| {
                element.aria_label(label)
            })
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.press = None;
                }),
            )
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                if !menu_contains_point(event.position, window, cx) {
                    this.clear(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy("key", cx)))
            .on_action(cx.listener(|this, _: &CopySelectionFromMenu, _, cx| this.copy("menu", cx)))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| this.select_all(window, cx)))
            .on_action(cx.listener(|this, _: &ClearSelection, window, cx| {
                if this.selection().is_empty() {
                    cx.propagate();
                } else {
                    this.clear(window, cx);
                }
            }))
            .a11y_synthetic_children({
                let a11y = self.a11y.clone();
                let revision = self.revision;
                move |builder| {
                    builder.parent_node().set_read_only();
                    if let Some((nodes, selection)) = a11y
                        .borrow_mut()
                        .nodes(|key| builder.synthetic_node_id((revision, key)))
                    {
                        for (id, node) in nodes {
                            builder.push_child(id, node);
                        }
                        if let Some(selection) = selection {
                            builder.parent_node().set_text_selection(selection);
                        }
                    }
                }
            })
            .on_a11y_action(Action::SetTextSelection, {
                let entity = cx.weak_entity();
                move |data, window, cx| {
                    if let Some(ActionData::SetTextSelection(selection)) = data {
                        let selection = *selection;
                        // Fails only when the view or window has gone.
                        entity
                            .update(cx, |this, cx| {
                                this.apply_a11y_selection_by_id(selection, window, cx)
                            })
                            .ok();
                    }
                }
            })
            .when(
                self.focus.is_focused(window) && window.last_input_was_keyboard(),
                |element| element.child(crate::control_shell::control_row_focus_ring(cx)),
            );
        overlay = motions!(overlay,
            SelectLeft => Left,
            SelectRight => Right,
            SelectUp => Up,
            SelectDown => Down,
            SelectWordLeft => WordLeft,
            SelectWordRight => WordRight,
            SelectRowStart => RowStart,
            SelectRowEnd => RowEnd,
            SelectTextStart => TextStart,
            SelectTextEnd => TextEnd,
        );

        for link in &frame.links {
            for (index, fragment) in link.fragments.iter().enumerate() {
                let bounds = fragment.bounds;
                let offset = bounds.origin - frame.bounds.origin;
                let target = div()
                    .id(link_fragment_id(self.revision, link.index, index))
                    .absolute()
                    .left(offset.x)
                    .top(offset.y)
                    .w(bounds.size.width)
                    .h(bounds.size.height)
                    .when(fragment.pointer, |target| {
                        style_link(target, &self.links[link.index].url, cx)
                    });
                if index != 0 {
                    overlay = overlay.child(target);
                    continue;
                }
                let action = self.link_action(link.index);
                let label = link.label.clone();
                let id = link.id;
                let entity = cx.weak_entity();
                let dispatch = move |action, window: &mut Window, cx: &mut App| {
                    if let Some(entity) = entity.upgrade()
                        && let Some(link) = entity.read(cx).visible_link_action(id)
                    {
                        link.dispatch(action, window, cx);
                    }
                };
                overlay = overlay.child(target
                    .role(Role::Link)
                    .track_focus(&action.focus)
                    .when(action.focus.is_focused(window) && window.last_input_was_keyboard(), |element| {
                        element.child(crate::control_shell::control_row_focus_ring(cx))
                    })
                    .a11y_synthetic_children({
                        let url = action.url.clone();
                        move |builder| write_link_node(builder.parent_node(), &label, &url)
                    })
                    .on_a11y_action(Action::Click, {
                        let dispatch = dispatch.clone();
                        move |_, window, cx| dispatch(Action::Click, window, cx)
                    })
                    .on_a11y_action(Action::Focus, move |_, window, cx| dispatch(Action::Focus, window, cx))
                    .on_click(move |event, window, cx| {
                        if matches!(event, ClickEvent::Keyboard(key) if key.button == KeyboardButton::Enter) {
                            activate(&action.url, "key", action.handler.as_ref(), window, cx);
                        }
                    }));
            }
        }
        if self.menu_enabled {
            let entity = cx.weak_entity();
            overlay = attach_context_menu(overlay, true, move |position, window, cx| {
                entity
                    .update(cx, |this, cx| this.menu(position, window, cx))
                    .ok()
                    .flatten()
            });
        }
        overlay
    }
}

gpui::actions!(rich_text, [CopySelectionFromMenu]);

/// The shared read-only text menu, including link copying and focus restoration.
pub(crate) fn selection_context_menu(
    id: impl Into<ElementId>,
    focus: FocusHandle,
    selection_empty: bool,
    value_empty: bool,
    link: Option<SharedString>,
    on_copy: Option<OnCopy>,
    cx: &App,
) -> Menu {
    let mut menu = Menu::new(id).action_disabled(
        yard_i18n::t(cx, "yard_ui.copy"),
        Box::new(CopySelectionFromMenu),
        Some(focus.clone()),
        selection_empty,
    );
    if let Some(url) = link {
        menu = menu.entry(yard_i18n::t(cx, "yard_ui.copy_link"), move |_, cx| {
            copy_to_clipboard(&url, "link", "menu", on_copy.as_ref(), cx);
        });
    }
    menu.action_disabled(
        yard_i18n::t(cx, "yard_ui.select_all"),
        Box::new(SelectAll),
        Some(focus),
        value_empty,
    )
}

pub(crate) fn copy_to_clipboard(
    text: &str,
    kind: &'static str,
    via: &'static str,
    on_copy: Option<&OnCopy>,
    cx: &mut App,
) {
    let _group = tracing::info_span!("rich-text-copy", kind, via).entered();
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned()));
    tracing::debug!(bytes = text.len(), "copied rich text");
    if let Some(on_copy) = on_copy {
        on_copy(text, cx);
    }
}

fn link_fragment_id(revision: u64, index: usize, fragment: usize) -> ElementId {
    format!("selectable-rich-text-link-{revision}-{index}-{fragment}").into()
}

fn visible_link_label(
    value: &str,
    range: &Range<usize>,
    layout: &Layout,
    rows: impl Iterator<Item = usize>,
) -> SharedString {
    let mut ranges: Vec<_> = rows
        .map(|row| layout.row_range(row))
        .map(|row| row.start.max(range.start)..row.end.min(range.end))
        .collect();
    ranges.sort_unstable_by_key(|range| range.start);
    let mut label = String::new();
    let mut end = range.start;
    for range in ranges {
        let start = range.start.max(end);
        if start < range.end {
            label.push_str(&value[start..range.end]);
            end = range.end;
        }
    }
    label.into()
}

impl Focusable for SelectableRichText {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SelectableRichText {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SelectableElement {
            entity: cx.entity(),
            measured: Rc::default(),
        }
    }
}

struct SelectableElement {
    entity: Entity<SelectableRichText>,
    measured: Rc<RefCell<Option<Rc<Layout>>>>,
}

impl SelectableElement {
    fn shape(
        content: &RichText,
        revision: u64,
        width: Pixels,
        measured: &RefCell<Option<Rc<Layout>>>,
        window: &Window,
        cx: &App,
    ) -> Rc<Layout> {
        let font_size = content.size.rems().to_pixels(crate::ui_font_size(cx));
        let key = LayoutKey {
            revision,
            width,
            font: crate::ui_font(cx),
            font_size,
            line_height: (font_size * 1.4).ceil(),
            color: content.color.hsla(cx),
            marked: None,
        };
        let mut measured = measured.borrow_mut();
        if let Some(layout) = measured.as_ref().filter(|layout| layout.key == key) {
            return layout.clone();
        }
        tracing::trace!("laying out selectable rich text");
        let layout = Rc::new(
            Layout::shape_runs(content.plain_text(), &content.runs(cx), key, window)
                .expect("rich text runs cover the entire text"),
        );
        *measured = Some(layout.clone());
        layout
    }
}

impl Element for SelectableElement {
    type RequestLayoutState = ();
    type PrepaintState = (Rc<Frame>, AnyElement);

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::View(self.entity.entity_id()))
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let text = self.entity.read(cx);
        let content = text.content.clone();
        let revision = text.revision;
        let measured = self.measured.clone();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.min_size.width = Pixels::ZERO.into();
        let layout = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(width) => width,
                AvailableSpace::MinContent | AvailableSpace::MaxContent => Pixels::MAX,
            });
            let layout = Self::shape(&content, revision, width, &measured, window, cx);
            let natural_width = (0..layout.row_count())
                .map(|row| layout.row_width(row))
                .fold(Pixels::ZERO, Pixels::max);
            let width = if layout.row_count() > layout.line_count() {
                width
            } else {
                width.min(natural_width)
            };
            size(width, layout.content_height())
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (frame, mut overlay) = self.entity.update(cx, |text, cx| {
            let layout = Self::shape(
                &text.content,
                text.revision,
                bounds.size.width,
                &self.measured,
                window,
                cx,
            );
            let rows = ((bounds.size.height / layout.line_height()).floor() as usize)
                .min(layout.row_count());
            let (id, links) =
                window.with_global_id("selectable-rich-text-document".into(), |id, window| {
                    let links = text
                        .links
                        .iter()
                        .enumerate()
                        .filter_map(|(index, link)| {
                            let fragments: Vec<_> = layout
                                .row_fragments(bounds.origin, link.range.clone(), 0..rows, false)
                                .filter_map(|(row, fragment)| {
                                    // TODO(bidi-rtl): enable pointer links when #40 gives
                                    // non-forward rows reliable hit geometry.
                                    // https://github.com/Riso-platform-factory/YARD/issues/51
                                    let pointer = layout.row_is_forward(row);
                                    let fragment = if pointer {
                                        fragment
                                    } else {
                                        // Use the row for keyboard focus and accessibility
                                        // when the link's own geometry is unreliable.
                                        Bounds::new(
                                            layout.row_origin(bounds.origin, row),
                                            size(layout.row_width(row), layout.line_height()),
                                        )
                                    };
                                    let bounds = fragment.intersect(&bounds);
                                    (bounds.size.width > Pixels::ZERO)
                                        .then_some((row, LinkFragment { bounds, pointer }))
                                })
                                .collect();
                            if fragments.is_empty() {
                                return None;
                            }
                            let label = if rows == layout.row_count() {
                                link.label.clone()
                            } else {
                                visible_link_label(
                                    &text.value,
                                    &link.range,
                                    &layout,
                                    fragments.iter().map(|(row, _)| *row),
                                )
                            };
                            let id = window.with_global_id(
                                link_fragment_id(text.revision, index, 0),
                                |id, _| node_id(id),
                            );
                            Some(VisibleLink {
                                index,
                                id,
                                label,
                                fragments: fragments
                                    .into_iter()
                                    .map(|(_, fragment)| fragment)
                                    .collect(),
                            })
                        })
                        .collect();
                    (node_id(id), links)
                });
            let frame = Rc::new(Frame {
                #[cfg(any(test, feature = "test-support"))]
                id,
                bounds,
                layout,
                links,
            });
            #[cfg(not(any(test, feature = "test-support")))]
            let _ = id;
            {
                let mut a11y = text.a11y.borrow_mut();
                a11y.set_source(
                    frame.layout.clone(),
                    text.value.clone(),
                    text.revision,
                    rows,
                );
                text.sync_a11y_selection(&mut a11y);
            }
            text.frame = Some(frame.clone());
            let overlay = text.overlay(&frame, window, cx).into_any_element();
            (frame, overlay)
        });
        overlay.layout_as_root(bounds.size.into(), window, cx);
        overlay.prepaint_at(bounds.origin, window, cx);
        (frame, overlay)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        (frame, overlay): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        tracing::trace!("painting selectable rich text");
        let selection = self.entity.read(cx).selection();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let rows = 0..frame.layout.row_count();
            let height = frame.layout.line_height();
            for (line, row) in frame.layout.lines_in(rows.clone()) {
                let origin = frame.layout.row_origin(bounds.origin, row);
                // A failed line is painted again with the next frame.
                line.paint_background(origin, height, TextAlign::Left, None, window, cx)
                    .ok();
            }
            if !selection.is_empty() {
                let focused =
                    crate::text_input::selection_has_focus(&self.entity.read(cx).focus, window, cx);
                let color = crate::text_input::selection_color(focused, cx);
                for fragment in frame.fragments(selection) {
                    window.paint_quad(fill(fragment, color));
                }
            }
            for (line, row) in frame.layout.lines_in(rows) {
                let origin = frame.layout.row_origin(bounds.origin, row);
                // A failed line is painted again with the next frame.
                line.paint(origin, height, TextAlign::Left, None, window, cx)
                    .ok();
            }
        });
        overlay.paint(window, cx);
        let entity = self.entity.downgrade();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                // Fails only when the view or window has gone.
                entity
                    .update(cx, |this, cx| this.drag(event, window, cx))
                    .ok();
            }
        });
    }
}

#[cfg(any(test, feature = "test-support"))]
fn set_node_bounds(node: &mut Node, bounds: Bounds<Pixels>, window: &Window) {
    let scale = window.scale_factor();
    let coordinate = |value| f64::from(f32::from(value) * scale);
    let bottom_right = bounds.bottom_right();
    node.set_bounds(gpui::accesskit::Rect {
        x0: coordinate(bounds.origin.x),
        y0: coordinate(bounds.origin.y),
        x1: coordinate(bottom_right.x),
        y1: coordinate(bottom_right.y),
    });
}
