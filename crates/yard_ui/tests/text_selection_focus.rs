//! Contract tests for `c4-text-input` section 4: the selection without focus.
//!
//! - One function gives the selection's colour from "has focus" to `TextInput`,
//!   `TextArea`, `SelectableRichText`, and `Markdown`: the theme's colour with
//!   focus in an active window, half its opacity otherwise.
//! - The component's own open context menu counts as focus.
//! - In forced colours the selection keeps its full colour.
//! - Gaining or losing focus, the window's activation included, repaints the
//!   selection.

#[cfg(feature = "test-support")]
#[path = "support/forced_colors.rs"]
mod scene_support;

use gpui::{
    AppContext, Background, Bounds, Context, Entity, EntityInputHandler, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyBinding, Modifiers, MouseButton, ParentElement, Pixels,
    Render, Styled, TestAppContext, VisualTestContext, Window, div, px, size,
};
use theme::ActiveTheme;
use yard_ui::{
    Markdown, Menu, RichText, SelectableRichText, TextArea, TextInput, bind_rich_text_keys,
    bind_text_area_keys, bind_text_input_keys, register_text_menu_provider, render_menu_overlay,
    v_flex,
};

gpui::actions!(text_selection_focus_tests, [NextFocus]);

#[cfg(target_os = "macos")]
const SELECT_ALL: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL: &str = "ctrl-a";

#[derive(Clone, Copy, Debug)]
enum Kind {
    Input,
    Area,
    RichText,
    Markdown,
}

enum Target {
    Input(Entity<TextInput>),
    Area(Entity<TextArea>),
    RichText(Entity<SelectableRichText>),
    Markdown(Entity<Markdown>),
}

impl Target {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        match self {
            Self::Input(e) => e.focus_handle(cx),
            Self::Area(e) => e.focus_handle(cx),
            Self::RichText(e) => e.focus_handle(cx),
            Self::Markdown(e) => e.focus_handle(cx),
        }
    }

    fn clone_entity(&self) -> Self {
        match self {
            Self::Input(e) => Self::Input(e.clone()),
            Self::Area(e) => Self::Area(e.clone()),
            Self::RichText(e) => Self::RichText(e.clone()),
            Self::Markdown(e) => Self::Markdown(e.clone()),
        }
    }
}

struct Host {
    root: FocusHandle,
    target: Target,
    sibling: Entity<TextInput>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.target {
            Target::Input(e) => div()
                .debug_selector(|| "target-box".into())
                .w(px(280.))
                .child(e.clone()),
            Target::Area(e) => div()
                .debug_selector(|| "target-box".into())
                .w(px(280.))
                .child(e.clone()),
            Target::RichText(e) => div()
                .debug_selector(|| "target-box".into())
                .w(px(280.))
                .child(e.clone()),
            Target::Markdown(e) => div()
                .debug_selector(|| "target-box".into())
                .w(px(280.))
                .child(e.clone()),
        };
        v_flex()
            .size_full()
            .relative()
            .key_context("TextSelectionFocusHost")
            .on_action(|_: &NextFocus, window, cx| window.focus_next(cx))
            .gap_4()
            .p_4()
            .track_focus(&self.root)
            .child(content)
            .child(
                div()
                    .debug_selector(|| "sibling-box".into())
                    .w(px(280.))
                    .child(self.sibling.clone()),
            )
            .child(render_menu_overlay(&self.root, window, cx))
    }
}

struct Harness {
    kind: Kind,
    target: Target,
    sibling: Entity<TextInput>,
    cx: VisualTestContext,
}

impl Harness {
    fn open(cx: &mut TestAppContext, kind: Kind) -> Self {
        Self::open_with_links(cx, kind, false)
    }

    fn open_with_links(cx: &mut TestAppContext, kind: Kind, with_link: bool) -> Self {
        let window = cx.open_window(size(px(640.), px(480.)), move |window, cx| {
            let target = match kind {
                Kind::Input => Target::Input(cx.new(|cx| {
                    let mut input = TextInput::new(window, cx);
                    input.set_text("hello world", cx);
                    input
                })),
                Kind::Area => Target::Area(cx.new(|cx| {
                    let mut area = TextArea::new(window, cx).rows(3);
                    area.set_text("hello world\nsecond line", cx);
                    area
                })),
                Kind::RichText => Target::RichText(cx.new(|cx| {
                    let content = if with_link {
                        RichText::new()
                            .text("hello ")
                            .link("link", "https://example.com")
                            .text(" world")
                    } else {
                        RichText::new().text("hello world")
                    };
                    SelectableRichText::new(content, window, cx).label("Rich text")
                })),
                Kind::Markdown => Target::Markdown(cx.new(|cx| {
                    let source = if with_link {
                        "hello [link](https://example.com) world"
                    } else {
                        "hello world"
                    };
                    Markdown::new(source, window, cx).label("Markdown doc")
                })),
            };
            let sibling = cx.new(|cx| {
                let mut input = TextInput::new(window, cx);
                input.set_text("sibling field", cx);
                input
            });
            Host {
                root: cx.focus_handle(),
                target,
                sibling,
            }
        });
        let (target, sibling) = window
            .root(cx)
            .expect("root view")
            .read_with(cx, |host, _| {
                (host.target.clone_entity(), host.sibling.clone())
            });
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            target.focus_handle(cx).focus(window, cx);
        });
        let mut h = Self {
            kind,
            target,
            sibling,
            cx: visual,
        };
        h.draw();
        h
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.cx.run_until_parked();
    }

    fn focus_target(&mut self) {
        self.cx.update(|window, cx| {
            self.target.focus_handle(cx).focus(window, cx);
        });
        self.draw();
    }

    fn focus_sibling(&mut self) {
        self.cx.update(|window, cx| {
            self.sibling.focus_handle(cx).focus(window, cx);
        });
        self.draw();
    }

    fn select_all(&mut self) {
        self.focus_target();
        self.cx.simulate_keystrokes(SELECT_ALL);
        self.draw();
    }

    fn target_bounds(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("target-box")
            .expect("target-box drawn")
    }

    fn assert_menu_open(&mut self, context: &str) {
        assert!(
            self.cx.debug_bounds("menu-surface").is_some(),
            "{:?} ({context}): expected menu surface to be open",
            self.kind
        );
        assert!(
            self.cx
                .update(|window, cx| Menu::a11y_nodes(window, cx))
                .is_some(),
            "{:?} ({context}): expected Menu::a11y_nodes to be Some",
            self.kind
        );
    }

    fn selection_point(&mut self) -> gpui::Point<Pixels> {
        let host = self.target_bounds();
        match &self.target {
            Target::Input(e) => self
                .cx
                .update(|window, cx| {
                    e.update(cx, |f, cx| f.bounds_for_range(1..4, host, window, cx))
                })
                .unwrap_or(host)
                .center(),
            Target::Area(e) => self
                .cx
                .update(|window, cx| {
                    e.update(cx, |f, cx| f.bounds_for_range(1..4, host, window, cx))
                })
                .unwrap_or(host)
                .center(),
            Target::RichText(e) => self
                .cx
                .update(|window, cx| e.update(cx, |f, _| f.bounds_for_bytes(1..4, window)))
                .into_iter()
                .next()
                .unwrap_or(host)
                .center(),
            Target::Markdown(e) => e
                .read_with(&self.cx, |f, _| f.bounds_for_bytes(1..4))
                .into_iter()
                .next()
                .unwrap_or(host)
                .center(),
        }
    }

    fn right_click(&mut self, at: gpui::Point<Pixels>) {
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        self.draw();
    }

    fn selection_quad_counts(&mut self) -> (usize, usize) {
        let region = self.target_bounds().dilate(px(1.));
        self.cx.update(|window, cx| {
            let base = cx.theme().players().local().selection;
            let full = Background::from(base);
            let dimmed = Background::from(base.opacity(0.5));
            let scale = window.scale_factor();
            let mut full_count = 0usize;
            let mut dimmed_count = 0usize;
            for quad in window.painted_quads() {
                let bounds = quad.bounds.map(|p| px(p.as_f32() / scale));
                if !bounds.intersects(&region) {
                    continue;
                }
                if quad.background == full {
                    full_count += 1;
                } else if quad.background == dimmed {
                    dimmed_count += 1;
                }
            }
            (full_count, dimmed_count)
        })
    }

    fn assert_selection_full(&mut self, context: &str) {
        let (full, dimmed) = self.selection_quad_counts();
        assert!(
            full > 0 && dimmed == 0,
            "{:?} ({context}): expected full selection quads only, got full={full}, dimmed={dimmed}",
            self.kind
        );
    }

    fn assert_selection_dimmed(&mut self, context: &str) {
        let (full, dimmed) = self.selection_quad_counts();
        assert!(
            dimmed > 0 && full == 0,
            "{:?} ({context}): expected dimmed selection quads only, got full={full}, dimmed={dimmed}",
            self.kind
        );
    }
}

fn init_app(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        register_text_menu_provider(cx);
        bind_text_input_keys(cx);
        bind_text_area_keys(cx);
        bind_rich_text_keys(cx);
        cx.bind_keys([KeyBinding::new(
            "tab",
            NextFocus,
            Some("TextSelectionFocusHost"),
        )]);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
}

fn for_all_components(cx: &mut TestAppContext, mut body: impl FnMut(&mut Harness)) {
    init_app(cx);
    for kind in [Kind::Input, Kind::Area, Kind::RichText, Kind::Markdown] {
        let mut h = Harness::open(cx, kind);
        body(&mut h);
    }
}

#[gpui::test]
fn selection_dims_on_focus_loss_and_restores_on_refocus(cx: &mut TestAppContext) {
    for_all_components(cx, |h| {
        h.select_all();
        h.assert_selection_full("focused in active window");

        h.focus_sibling();
        h.assert_selection_dimmed("unfocused in active window");

        h.focus_target();
        h.assert_selection_full("refocused in active window");
    });
}

#[gpui::test]
fn selection_dims_when_window_is_inactive_and_restores_on_activation(cx: &mut TestAppContext) {
    for_all_components(cx, |h| {
        h.select_all();
        h.assert_selection_full("focused in active window");

        h.cx.deactivate_window();
        h.draw();
        h.assert_selection_dimmed("focused in inactive window");

        h.cx.update(|window, _| window.activate_window());
        h.draw();
        h.assert_selection_full("window reactivated while focused");
    });
}

#[gpui::test]
fn own_context_menu_counts_as_focus_only_in_active_window(cx: &mut TestAppContext) {
    for_all_components(cx, |h| {
        h.select_all();
        h.assert_selection_full("before opening context menu");

        let point = h.selection_point();
        h.right_click(point);
        h.assert_selection_full("own context menu open in active window");

        h.assert_menu_open("before Escape");
        h.cx.simulate_keystrokes("escape");
        h.draw();
        assert!(h.cx.debug_bounds("menu-surface").is_none());
        h.assert_selection_full("after closing own context menu with Escape");

        let point = h.selection_point();
        h.right_click(point);
        h.assert_menu_open("before deactivation");
        h.cx.deactivate_window();
        h.draw();
        assert!(h.cx.debug_bounds("menu-surface").is_none());
        h.assert_selection_dimmed("own context menu closed on deactivation");

        h.cx.update(|window, _| window.activate_window());
        h.draw();
        assert!(h.cx.debug_bounds("menu-surface").is_none());
        h.assert_selection_full("own context menu still closed after reactivation");
    });
}

#[gpui::test]
fn other_fields_open_context_menu_does_not_count_as_focus(cx: &mut TestAppContext) {
    for_all_components(cx, |h| {
        h.select_all();
        h.assert_selection_full("before moving to sibling");

        h.focus_sibling();
        h.cx.simulate_keystrokes("shift-f10");
        h.draw();
        h.assert_menu_open("sibling context menu opened with shift-f10");
        h.assert_selection_dimmed("sibling context menu open");
    });
}

#[gpui::test]
fn focus_on_inner_link_keeps_selection_full_and_sibling_focus_dims_it(cx: &mut TestAppContext) {
    init_app(cx);
    for kind in [Kind::RichText, Kind::Markdown] {
        let mut h = Harness::open_with_links(cx, kind, true);
        h.select_all();
        h.assert_selection_full("document focused with everything selected");

        let target_focus = h.cx.read(|cx| h.target.focus_handle(cx));
        assert!(
            h.cx.update(|window, _| target_focus.is_focused(window)),
            "{kind:?}: document root holds focus before tab"
        );

        h.cx.simulate_keystrokes("tab");
        h.draw();
        let (on_root, inside) = h.cx.update(|window, cx| {
            (
                target_focus.is_focused(window),
                target_focus.contains_focused(window, cx),
            )
        });
        assert!(
            !on_root && inside,
            "{kind:?}: tab should move focus onto the inner link (on_root={on_root}, inside={inside})"
        );
        h.assert_selection_full("focus moved to inner link");

        h.focus_sibling();
        assert!(
            !h.cx
                .update(|window, cx| target_focus.contains_focused(window, cx)),
            "{kind:?}: focus left the component for the sibling"
        );
        h.assert_selection_dimmed("focus moved to sibling");
    }
}

#[cfg(feature = "test-support")]
#[test]
fn forced_colors_keeps_full_highlight_color_with_and_without_focus() {
    use gpui::Keystroke;
    use scene_support::{
        AQUATIC, DESERT, NIGHT_SKY, RoleSlot, SceneHarness, hsla_bytes, is_opaque, probe_box,
        role_bytes,
    };
    use std::{cell::RefCell, rc::Rc};

    for (palette_name, roles) in [
        ("Aquatic", AQUATIC),
        ("Desert", DESERT),
        ("Night sky", NIGHT_SKY),
    ] {
        for kind in [Kind::Input, Kind::Area, Kind::RichText, Kind::Markdown] {
            let slot: Rc<RefCell<Option<Target>>> = Rc::default();
            let sibling_slot: Rc<RefCell<Option<Entity<TextInput>>>> = Rc::default();
            let slot_out = slot.clone();
            let sibling_out = sibling_slot.clone();

            let mut harness = SceneHarness::open_forced(
                roles,
                size(px(640.), px(420.)),
                move |bounds, window, cx| {
                    let target = slot
                        .borrow_mut()
                        .get_or_insert_with(|| match kind {
                            Kind::Input => Target::Input(cx.new(|cx| {
                                let mut input = TextInput::new(window, cx);
                                input.set_text("hello world", cx);
                                input
                            })),
                            Kind::Area => Target::Area(cx.new(|cx| {
                                let mut area = TextArea::new(window, cx).rows(3);
                                area.set_text("hello world", cx);
                                area
                            })),
                            Kind::RichText => Target::RichText(cx.new(|cx| {
                                SelectableRichText::new(
                                    RichText::new().text("hello world"),
                                    window,
                                    cx,
                                )
                                .label("Forced rich text")
                            })),
                            Kind::Markdown => Target::Markdown(cx.new(|cx| {
                                Markdown::new("hello world", window, cx).label("Forced markdown")
                            })),
                        })
                        .clone_entity();
                    let sibling = sibling_slot
                        .borrow_mut()
                        .get_or_insert_with(|| cx.new(|cx| TextInput::new(window, cx)))
                        .clone();
                    let target_el = match target {
                        Target::Input(e) => div().w(px(280.)).child(e).into_any_element(),
                        Target::Area(e) => div().w(px(280.)).child(e).into_any_element(),
                        Target::RichText(e) => div().w(px(280.)).child(e).into_any_element(),
                        Target::Markdown(e) => div().w(px(280.)).child(e).into_any_element(),
                    };
                    v_flex()
                        .size_full()
                        .gap_4()
                        .child(probe_box(bounds, "target", target_el))
                        .child(probe_box(
                            bounds,
                            "sibling",
                            div().w(px(280.)).child(sibling),
                        ))
                        .into_any_element()
                },
            );

            let (target_focus, sibling_focus) = harness.update_window(|_, cx| {
                bind_rich_text_keys(cx);
                let target = slot_out.borrow().as_ref().unwrap().focus_handle(cx);
                let sibling = sibling_out.borrow().as_ref().unwrap().focus_handle(cx);
                (target, sibling)
            });

            harness.update_window(|window, cx| {
                target_focus.focus(window, cx);
            });
            harness.settle();
            harness.update_window(|window, cx| {
                let target = slot_out.borrow().as_ref().unwrap().clone_entity();
                match target {
                    Target::Input(e) => {
                        e.update(cx, |f, cx| f.set_selected_text_range(0..11, window, cx));
                    }
                    Target::Area(e) => {
                        e.update(cx, |f, cx| f.set_selected_text_range(0..11, window, cx));
                    }
                    Target::RichText(_) | Target::Markdown(_) => {
                        let keystroke = Keystroke::parse(SELECT_ALL).expect("valid shortcut");
                        window.dispatch_keystroke(keystroke, cx);
                    }
                }
            });
            let focused_scene = harness.draw();

            let highlight = role_bytes(roles, RoleSlot::Highlight);
            let region = harness.box_bounds("target");
            let check_opaque_highlight = |scene: &scene_support::SceneSnapshot, label: &str| {
                let found = scene.quads_in(region).into_iter().any(|q| {
                    q.bounds.size.width > px(4.)
                        && q.solid_bg()
                            .is_some_and(|bg| is_opaque(bg) && hsla_bytes(bg) == highlight)
                });
                assert!(
                    found,
                    "{palette_name} {kind:?} ({label}): expected opaque Highlight selection quad"
                );
            };
            check_opaque_highlight(&focused_scene, "focused");

            harness.update_window(|window, cx| {
                sibling_focus.focus(window, cx);
            });
            let unfocused_scene = harness.draw();
            check_opaque_highlight(&unfocused_scene, "unfocused");

            // Restoring the normal theme makes the unfocused selection half-opaque again.
            harness.disable_forced_colors();
            let normal_unfocused = harness.draw();
            let expected_dimmed =
                harness.update_window(|_, cx| cx.theme().players().local().selection.opacity(0.5));
            let dimmed_bytes = hsla_bytes(expected_dimmed);
            let has_dimmed = normal_unfocused.quads_in(region).into_iter().any(|q| {
                q.bounds.size.width > px(4.)
                    && q.background
                        .is_some_and(|bg| hsla_bytes(bg) == dimmed_bytes)
            });
            assert!(
                has_dimmed,
                "{palette_name} {kind:?} (normal theme unfocused): expected dimmed selection quad after leaving forced colors"
            );
        }
    }
}
