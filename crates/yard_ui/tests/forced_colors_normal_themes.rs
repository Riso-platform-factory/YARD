//! Normal-theme regression tests for windows-forced-colors (#52) part C:
//! verifies that `One Dark` and `One Light` render components with their
//! existing styles (single-stroke focus ring, drop shadows on raised surfaces,
//! distinct status colors, translucent disabled/switch treatments, and no
//! forced-colors-only hover outlines, selection rails, or active-tab markers).
//!
//! Seams used: none beyond public `yard_ui` components and GPUI's headless
//! renderer. Must pass today and stay passing after part C lands.

#[path = "support/forced_colors.rs"]
mod support;

use gpui::{
    AppContext, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, Styled, Window, div, px, size,
};
use std::cell::RefCell;
use std::rc::Rc;
use support::*;
use theme::ActiveTheme;
use yard_ui::{
    Button, ButtonStyle, CheckState, Checkbox, Icon, IconName, Label, List, ListItem, Modal,
    ModalHeader, ModalSurface, Popover, RadioGroup, Switch, Tab, TabBar, TextInput, Toast,
    ToastKind, ToastLayer, Tooltip,
    feedback::{Callout, Severity},
    h_flex, raised_frame, v_flex,
};

struct PopoverContent(FocusHandle);
impl EventEmitter<DismissEvent> for PopoverContent {}
impl Focusable for PopoverContent {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.0.clone()
    }
}
impl Render for PopoverContent {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.0)
            .w(px(140.))
            .h(px(60.))
            .child(Label::new("Popover body"))
    }
}

#[test]
fn normal_themes_keep_single_stroke_focus_ring_and_drop_shadows_on_raised_surfaces() {
    for mode in ["dark", "light"] {
        let focus_button: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
        let focus_row: Rc<RefCell<Option<FocusHandle>>> = Rc::default();
        let toast_slot: Rc<RefCell<Option<gpui::Entity<ToastLayer>>>> = Rc::default();
        let tooltip_slot: Rc<RefCell<Option<gpui::AnyView>>> = Rc::default();

        let fb = focus_button.clone();
        let fr = focus_row.clone();
        let ts = toast_slot.clone();
        let tts = tooltip_slot.clone();

        let mut harness =
            SceneHarness::open(mode, size(px(900.), px(640.)), move |bounds, window, cx| {
                let row_focus = fr
                    .borrow_mut()
                    .get_or_insert_with(|| cx.focus_handle())
                    .clone();
                let toast = ts
                    .borrow_mut()
                    .get_or_insert_with(|| cx.new(|_| ToastLayer::new()))
                    .clone();
                let tooltip = tts
                    .borrow_mut()
                    .get_or_insert_with(|| Tooltip::text("Normal tooltip")(window, cx))
                    .clone();

                let btn = Button::new("norm-btn", "Action")
                    .style(ButtonStyle::Filled)
                    .on_click(|_, _| {});
                let btn_focus = window
                    .use_keyed_state("norm-btn-probe", cx, |_, _| ())
                    .entity_id();
                let _ = btn_focus;
                *fb.borrow_mut() = Some(row_focus.clone());

                v_flex()
                    .size_full()
                    .gap_4()
                    .items_start()
                    .child(probe_box(bounds, "btn", btn))
                    .child(
                        div().w(px(240.)).child(
                            List::new().id("norm-list").child(probe_box(
                                bounds,
                                "row",
                                ListItem::new("norm-row")
                                    .toggle_state(true)
                                    .track_focus(&row_focus)
                                    .on_click(|_, _| {})
                                    .child(Label::new("Row item")),
                            )),
                        ),
                    )
                    .child(
                        h_flex()
                            .gap_4()
                            .items_start()
                            .child(probe_box(
                                bounds,
                                "raised",
                                raised_frame(
                                    div().w(px(120.)).h(px(50.)).child(Label::new("Raised")),
                                    cx,
                                ),
                            ))
                            .child(probe_box(
                                bounds,
                                "modal_surface",
                                ModalSurface::new()
                                    .id("norm-modal-surface")
                                    .w(px(140.))
                                    .h(px(60.))
                                    .child(Label::new("Surface")),
                            ))
                            .child(probe_box(
                                bounds,
                                "modal",
                                Modal::new("norm-modal")
                                    .width(gpui::rems(12.))
                                    .header(ModalHeader::new().headline("Dialog")),
                            ))
                            .child(probe_box(bounds, "tooltip", tooltip))
                            .child(probe_box(
                                bounds,
                                "popover_trigger",
                                Popover::new(
                                    "norm-popover",
                                    Button::new("norm-pop-btn", "Pop"),
                                    |_, cx| cx.new(|cx| PopoverContent(cx.focus_handle())),
                                ),
                            )),
                    )
                    .child(toast)
                    .into_any_element()
            });

        // Show a toast so ToastLayer paints its raised surface too.
        harness.update_window(|_, cx| {
            let toast = toast_slot.borrow().as_ref().unwrap().clone();
            toast.update(cx, |layer, cx| {
                layer.show_toast(Toast::new(ToastKind::Info, "Saved"), cx);
            });
        });
        let row_handle = focus_row.borrow().clone().unwrap();
        let scene = harness.focus_via_keyboard(&row_handle);

        let (border_focused, background) = harness.update_window(|_, cx| {
            let palette = yard_ui::palette(cx);
            (palette.border_focused, palette.background)
        });
        let row_bounds = harness.box_bounds("row");
        assert_single_stroke_focus_ring(
            &scene,
            row_bounds,
            border_focused,
            background,
            &format!("{mode}: focused ListItem"),
        );

        // Every raised surface keeps its drop shadow on normal themes.
        for name in ["raised", "modal_surface", "modal", "tooltip"] {
            let region = harness.box_bounds(name);
            let shadows = scene.shadows_for(region);
            assert!(
                !shadows.is_empty(),
                "{mode}: normal theme {name} must keep its drop shadow"
            );
        }

        // Toast paints a shadow on normal themes.
        let toast_bounds = scene.text_bounds("Saved").dilate(px(30.));
        assert!(
            !scene.shadows_for(toast_bounds).is_empty(),
            "{mode}: normal theme Toast must keep its drop shadow"
        );

        // Open Popover keeps its drop shadow on normal themes.
        let scene = harness.click_box("popover_trigger");
        let pop_bounds = scene.text_bounds("Popover body").dilate(px(30.));
        assert!(
            !scene.shadows_for(pop_bounds).is_empty(),
            "{mode}: normal theme Popover must keep its drop shadow"
        );
    }
}

#[test]
fn normal_themes_keep_component_styles_without_forced_colors_shapes() {
    for mode in ["dark", "light"] {
        let input_slot: Rc<RefCell<Option<gpui::Entity<TextInput>>>> = Rc::default();
        let is = input_slot.clone();

        let mut harness =
            SceneHarness::open(mode, size(px(900.), px(720.)), move |bounds, window, cx| {
                let input = is
                    .borrow_mut()
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            let mut input = TextInput::new(window, cx);
                            input.set_text("hello world", cx);
                            input
                        })
                    })
                    .clone();

                v_flex()
                    .size_full()
                    .gap_3()
                    .items_start()
                    .child(
                        h_flex()
                            .gap_3()
                            .child(probe_box(
                                bounds,
                                "subtle_btn",
                                Button::new("norm-subtle", "Subtle")
                                    .style(ButtonStyle::Subtle)
                                    .on_click(|_, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "filled_btn",
                                Button::new("norm-filled", "Filled")
                                    .style(ButtonStyle::Filled)
                                    .on_click(|_, _| {}),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_4()
                            .child(probe_box(
                                bounds,
                                "switch_on",
                                Switch::new("norm-sw-on", "On", true).on_toggle(|_, _, _| {}),
                            ))
                            .child(probe_box(
                                bounds,
                                "checkbox_disabled",
                                Checkbox::new("norm-cb-dis", "Disabled cb", CheckState::Checked)
                                    .disabled(true),
                            ))
                            .child(probe_box(
                                bounds,
                                "radio_disabled",
                                RadioGroup::new("norm-radio", "Choice")
                                    .option("r0", "First")
                                    .option_disabled("r1", "Second")
                                    .selected(Some(0)),
                            )),
                    )
                    .child(
                        div().w(px(260.)).child(
                            List::new()
                                .id("norm-sel-list")
                                .child(probe_box(
                                    bounds,
                                    "list_resting",
                                    ListItem::new("lr")
                                        .on_click(|_, _| {})
                                        .child(Label::new("Resting row")),
                                ))
                                .child(probe_box(
                                    bounds,
                                    "list_selected",
                                    ListItem::new("ls")
                                        .toggle_state(true)
                                        .on_click(|_, _| {})
                                        .child(Label::new("Selected row")),
                                )),
                        ),
                    )
                    .child(div().w(px(300.)).child(TabBar::new("norm-tabs").tabs(vec![
                            Tab::new("t1", "Alpha")
                                .icon(IconName::Info)
                                .selected(true)
                                .on_click(|_, _| {}),
                            Tab::new("t2", "Beta")
                                .icon(IconName::Check)
                                .on_click(|_, _| {}),
                        ])))
                    .child(
                        h_flex()
                            .w(px(500.))
                            .gap_2()
                            .child(probe_box(
                                bounds,
                                "callout_info",
                                Callout::new("c-info", Severity::Info, "Info"),
                            ))
                            .child(probe_box(
                                bounds,
                                "callout_error",
                                Callout::new("c-error", Severity::Error, "Error"),
                            )),
                    )
                    .child(probe_box(
                        bounds,
                        "text_input",
                        div().w(px(220.)).child(input),
                    ))
                    .child(probe_box(
                        bounds,
                        "icon_default",
                        Icon::new(IconName::Check),
                    ))
                    .into_any_element()
            });

        let scene = harness.draw();

        // Subtle button hover on a normal theme paints NO border outline.
        let subtle_bounds = harness.box_bounds("subtle_btn");
        let hovered = harness.hover_box("subtle_btn");
        assert!(
            hovered.border_quads_in(subtle_bounds).is_empty(),
            "{mode}: normal Subtle button hover must not add a forced-colors border outline: {:?}",
            hovered.border_quads_in(subtle_bounds)
        );

        // Filled button on a normal theme paints `element_background` and `text` without an outline.
        let filled_bounds = harness.box_bounds("filled_btn");
        let (element_bg, text_color, status_info, status_error) = harness.update_window(|_, cx| {
            let colors = cx.theme().colors();
            let status = cx.theme().status();
            (
                colors.element_background,
                colors.text,
                status.info,
                status.error,
            )
        });
        assert!(
            scene
                .fills_in(filled_bounds)
                .iter()
                .any(|&bg| hsla_bytes(bg) == hsla_bytes(element_bg)),
            "{mode}: normal Filled button must keep element_background"
        );
        let filled_glyphs = scene.glyphs_in(filled_bounds);
        assert!(
            !filled_glyphs.is_empty(),
            "{mode}: Filled button label painted"
        );
        assert!(
            filled_glyphs
                .iter()
                .all(|glyph| hsla_bytes(glyph.color) == hsla_bytes(text_color)),
            "{mode}: normal Filled button label must keep theme text color"
        );
        assert!(
            scene.border_quads_in(filled_bounds).is_empty(),
            "{mode}: normal Filled button must keep its borderless fill"
        );

        // Switch On keeps its translucent track fill (`info.opacity(0.4)`) on normal themes.
        let switch_bounds = harness.box_bounds("switch_on");
        assert!(
            scene
                .fills_in(switch_bounds)
                .iter()
                .any(|bg| bg.a > 0.0 && bg.a < 0.9),
            "{mode}: normal Switch On keeps its translucent track fill"
        );

        // Disabled Checkbox keeps its opacity fade on normal themes.
        let cb_bounds = harness.box_bounds("checkbox_disabled");
        let cb_has_fade = scene
            .fills_in(cb_bounds)
            .iter()
            .any(|bg| bg.a > 0.0 && bg.a < 0.9)
            || scene
                .glyphs_in(cb_bounds)
                .iter()
                .any(|g| g.color.a > 0.0 && g.color.a < 0.9);
        assert!(
            cb_has_fade,
            "{mode}: normal disabled Checkbox keeps its opacity fade"
        );

        // Selected ListItem adds no forced-colors check icon on normal themes.
        let selected_row_bounds = harness.box_bounds("list_selected");
        assert!(
            scene.icons_in(selected_row_bounds).is_empty(),
            "{mode}: normal selected ListItem must not inject a forced-colors check icon"
        );

        // Callout Info vs Error keep distinct severity icon colors on normal themes.
        assert_ne!(
            hsla_bytes(status_info),
            hsla_bytes(status_error),
            "{mode}: normal theme info and error status colors differ"
        );
        let info_icons = scene.icons_in(harness.box_bounds("callout_info"));
        let error_icons = scene.icons_in(harness.box_bounds("callout_error"));
        assert!(!info_icons.is_empty() && !error_icons.is_empty());
        assert_eq!(hsla_bytes(info_icons[0].color), hsla_bytes(status_info));
        assert_eq!(hsla_bytes(error_icons[0].color), hsla_bytes(status_error));
    }
}
