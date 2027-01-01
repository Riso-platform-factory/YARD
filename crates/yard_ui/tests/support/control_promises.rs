//! Shared table of the six core interactive controls and AccessKit helpers for
//! `control_promises` and `control_promises_logging`.

use super::platform;
use gpui::{
    AnyElement, AnyWindowHandle, AppContext as _, Bounds, Context, FocusHandle, InteractiveElement,
    IntoElement, ParentElement, Point, Render, StatefulInteractiveElement, Styled, Window,
    WindowBounds, WindowOptions,
    accesskit::{Action as A11yAction, ActionRequest, Node, NodeId, Role, TreeId, TreeUpdate},
    div, px, size,
};
use std::{
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use yard_ui::{
    Button, CheckState, Checkbox, CustomControl, IconButton, IconName, Label, RadioGroup, Switch,
    v_flex,
};

pub const VIEWPORT_HEIGHT: f32 = 160.;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControlKind {
    Checkbox,
    Switch,
    RadioOption,
    Button,
    IconButton,
    CustomControl,
}

impl ControlKind {
    pub const ALL: [Self; 6] = [
        Self::Checkbox,
        Self::Switch,
        Self::RadioOption,
        Self::Button,
        Self::IconButton,
        Self::CustomControl,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Checkbox => "checkbox",
            Self::Switch => "switch",
            Self::RadioOption => "radio_option",
            Self::Button => "button",
            Self::IconButton => "icon_button",
            Self::CustomControl => "custom_control",
        }
    }

    pub fn role(self) -> Role {
        match self {
            Self::Checkbox => Role::CheckBox,
            Self::Switch => Role::Switch,
            Self::RadioOption => Role::RadioButton,
            Self::Button | Self::IconButton | Self::CustomControl => Role::Button,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Checkbox => "Wrap lines",
            Self::Switch => "Live preview",
            Self::RadioOption => "Dark mode",
            Self::Button => "Apply",
            Self::IconButton => "Pin item",
            Self::CustomControl => "Star item",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Checkbox => "cp-checkbox",
            Self::Switch => "cp-switch",
            Self::RadioOption => "cp-radio-option",
            Self::Button => "cp-button",
            Self::IconButton => "cp-icon-button",
            Self::CustomControl => "cp-custom-control",
        }
    }

    pub fn span_id(self) -> &'static str {
        match self {
            Self::RadioOption => "cp-radio-group",
            other => other.id(),
        }
    }

    pub fn selector(self) -> &'static str {
        self.id()
    }
}

pub struct BuildOptions {
    pub disabled: bool,
    pub with_handler: bool,
    pub focus: Option<FocusHandle>,
    pub on_activate: Rc<dyn Fn()>,
}

pub fn build_control(kind: ControlKind, opts: BuildOptions) -> AnyElement {
    let id = kind.id();
    let label = kind.label();
    let on_activate = opts.on_activate;
    let element = match kind {
        ControlKind::Checkbox => {
            let mut control =
                Checkbox::new(id, label, CheckState::Unchecked).disabled(opts.disabled);
            if let Some(focus) = opts.focus {
                control = control.with_focus_handle(focus);
            }
            if opts.with_handler {
                control = control.on_change(move |_, _, _| on_activate());
            }
            control.into_any_element()
        }
        ControlKind::Switch => {
            let mut control = Switch::new(id, label, false).disabled(opts.disabled);
            if let Some(focus) = opts.focus {
                control = control.with_focus_handle(focus);
            }
            if opts.with_handler {
                control = control.on_toggle(move |_, _, _| on_activate());
            }
            control.into_any_element()
        }
        ControlKind::RadioOption => {
            let mut group = RadioGroup::new("cp-radio-group", "Theme")
                .option(id, label)
                .option("cp-radio-other", "Light mode")
                .disabled(opts.disabled);
            if let Some(focus) = opts.focus {
                group = group.with_focus_handle(focus);
            }
            if opts.with_handler {
                group = group.on_change(move |_, _, _| on_activate());
            }
            group.into_any_element()
        }
        ControlKind::Button => {
            let mut control = Button::new(id, label).disabled(opts.disabled);
            if let Some(focus) = opts.focus {
                control = control.with_focus_handle(focus);
            }
            if opts.with_handler {
                control = control.on_click(move |_, _| on_activate());
            }
            control.into_any_element()
        }
        ControlKind::IconButton => {
            let mut control = IconButton::new(id, IconName::Check)
                .aria_label(label)
                .disabled(opts.disabled);
            if let Some(focus) = opts.focus {
                control = control.with_focus_handle(focus);
            }
            if opts.with_handler {
                control = control.on_click(move |_, _| on_activate());
            }
            control.into_any_element()
        }
        ControlKind::CustomControl => {
            let focus = opts
                .focus
                .expect("CustomControl always requires a caller-owned FocusHandle");
            let mut control = CustomControl::new(id, focus, label)
                .disabled(opts.disabled)
                .px_2()
                .py_1()
                .child(Label::new(label));
            if opts.with_handler {
                control = control.on_click(move |_, _| on_activate());
            }
            control.into_any_element()
        }
    };
    div()
        .debug_selector(move || kind.selector().into())
        .child(element)
        .into_any_element()
}

pub fn find_node<'a>(tree: &'a TreeUpdate, role: Role, label: &str) -> (NodeId, &'a Node) {
    tree.nodes
        .iter()
        .find(|(_, node)| node.role() == role && node.label() == Some(label))
        .map(|(id, node)| (*id, node))
        .unwrap_or_else(|| {
            let summary: Vec<_> = tree
                .nodes
                .iter()
                .map(|(id, node)| (id, node.role(), node.label().map(str::to_owned)))
                .collect();
            panic!("missing AccessKit node ({role:?}, {label:?}) in {summary:#?}")
        })
}

struct A11yControlView {
    kind: ControlKind,
    disabled: bool,
    with_handler: bool,
    offscreen: bool,
    focus: FocusHandle,
    count: Arc<AtomicUsize>,
}

impl Render for A11yControlView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let count = self.count.clone();
        let control = build_control(
            self.kind,
            BuildOptions {
                disabled: self.disabled,
                with_handler: self.with_handler,
                focus: Some(self.focus.clone()),
                on_activate: Rc::new(move || {
                    count.fetch_add(1, Ordering::SeqCst);
                }),
            },
        );
        let mut content = v_flex().w_full();
        if self.offscreen {
            content = content.child(div().w_full().h(px(320.)).flex_none());
        }
        div()
            .id("a11y-scroll-viewport")
            .w_full()
            .h(px(VIEWPORT_HEIGHT))
            .overflow_y_scroll()
            .child(content.child(control))
    }
}

pub fn run_a11y_action(
    kind: ControlKind,
    disabled: bool,
    with_handler: bool,
    offscreen: bool,
    action: Option<A11yAction>,
) -> (usize, Node) {
    let count = Arc::new(AtomicUsize::new(0));
    let recorded_node = Arc::new(Mutex::new(None));
    let count_in = count.clone();
    let node_out = recorded_node.clone();

    platform::run_with_text_input_probe(yard_ui::init, move |probe, cx| async move {
        let window = cx
            .update(|cx| {
                cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Point::default(),
                            size(px(360.), px(VIEWPORT_HEIGHT)),
                        ))),
                        ..Default::default()
                    },
                    move |_, cx| {
                        cx.new(|cx| A11yControlView {
                            kind,
                            disabled,
                            with_handler,
                            offscreen,
                            focus: cx.focus_handle(),
                            count: count_in,
                        })
                    },
                )
            })
            .await
            .expect("open test a11y window");

        probe.activate_a11y();
        let _ = cx.update(|cx| {
            AnyWindowHandle::from(window).update(cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                assert!(window.is_a11y_active());
            })
        });

        let tree = probe.a11y_tree();
        let (node_id, node) = find_node(&tree, kind.role(), kind.label());
        *node_out.lock().unwrap_or_else(|e| e.into_inner()) = Some(node.clone());

        if let Some(action) = action {
            probe.dispatch_a11y_action(ActionRequest {
                action,
                target_tree: TreeId::ROOT,
                target_node: node_id,
                data: None,
            });
            for _ in 0..32 {
                probe.settle(&cx).await;
            }
        }
    });

    (
        count.load(Ordering::SeqCst),
        recorded_node
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .expect("node recorded"),
    )
}
