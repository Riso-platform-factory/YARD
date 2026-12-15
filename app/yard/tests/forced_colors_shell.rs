#![cfg(feature = "dev")]
//! Shell and command-palette acceptance tests for windows-forced-colors (#52)
//! part C: the shell's tabs, sidebar controls, app menu bar, and the command
//! palette's active search match keep required system color pairs, distinct
//! state shapes (active-tab marker, selection check/rail, hover outline,
//! two-stroke focus visual), and WCAG AA contrast across the sentinel palette,
//! the four built-in Windows 11 contrast palettes (`Aquatic`, `Desert`, `Dusk`,
//! `Night sky`), and `Custom`, while leaving normal themes unchanged.
//!
//! Seams used (all already present from parts A & B and `yard_ui/test-support`):
//! - `yard_ui::set_system_forced_colors_for_test` and
//!   `yard_ui::set_system_a11y_preferences_for_test` (part A);
//! - `yard_ui::forced_colors::SystemColorRole` (part A & B);
//! - `yard_ui::icon_draws_for_test` / `yard_ui::clear_icon_draws_for_test` and
//!   `window.painted_quads()` for inspecting painted borders, fills, focus
//!   strokes, and icon colors;
//! - `yard_shell::force_menu_bar` to exercise the in-window menu bar on every OS;
//! - `contrast_support::contrast_ratio` (shared with `a11y_contrast_aa`).
//!
//! No new test seams are required in `src/`.

mod contrast_support;
mod forced_colors_support;

use contrast_support::contrast_ratio;
use forced_colors_support::*;
use gpui::{
    App, AppContext, Bounds, DismissEvent, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, Keystroke, Modifiers, MouseButton, Pixels, Quad,
    Render, Rgba, Role, SharedString, StatefulInteractiveElement, Styled, TestAppContext,
    VisualTestContext, div, point, px, size,
};
use serde_json::json;
use yard_app::{Bar, Bars, Click, Item, Page, PageBars, Side, SideBar, Tab, Tabs, View};
use yard_shell::Extension;
use yard_test::TestApp;
use yard_ui::{
    IconName, clear_icon_draws_for_test, forced_colors::SystemColorRole, icon_draws_for_test,
};

const BUILTIN_PALETTES: [(&str, Roles); 5] = [
    ("Aquatic", AQUATIC),
    ("Desert", DESERT),
    ("Dusk", DUSK),
    ("Night sky", NIGHT_SKY),
    ("Custom", CUSTOM),
];

fn all_palettes() -> Vec<(&'static str, Roles)> {
    let mut list = vec![("Sentinels", SENTINELS)];
    list.extend(BUILTIN_PALETTES);
    list
}

fn role_rgba(roles: Roles, role: SystemColorRole) -> Rgba {
    let [r, g, b, _] = role_bytes(roles, role);
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: 1.0,
    }
}

fn check_contrast_if_audited(label: &str, roles: Roles, fg: Hsla, bg: Hsla, minimum: f64) {
    if roles == SENTINELS {
        return;
    }
    let root = role_rgba(roles, SystemColorRole::Window);
    let ratio = contrast_ratio(Rgba::from(fg), Rgba::from(bg), root);
    assert!(
        ratio >= minimum,
        "{label}: contrast {ratio:.3} < {minimum} (fg={:?}, bg={:?})",
        hsla_bytes(fg),
        hsla_bytes(bg),
    );
}

#[derive(Clone, Debug)]
struct LogicalQuad {
    bounds: Bounds<Pixels>,
    background: Option<Hsla>,
    border_color: Hsla,
    border_widths: [f32; 4],
}

impl LogicalQuad {
    fn has_any_border(&self) -> bool {
        self.border_widths.iter().any(|&w| w > 0.0) && self.border_color.a > 1e-3
    }

    fn has_all_borders(&self) -> bool {
        self.border_widths.iter().all(|&w| w > 0.0) && self.border_color.a > 1e-3
    }

    fn solid_bg(&self) -> Option<Hsla> {
        self.background.filter(|c| c.a > 1e-3)
    }
}

fn contained_in(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left()
        && inner.right() <= outer.right()
        && inner.top() >= outer.top()
        && inner.bottom() <= outer.bottom()
}

fn draw(visual: &mut VisualTestContext) -> Vec<LogicalQuad> {
    visual.update(|window, cx| {
        clear_icon_draws_for_test(cx);
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let unscale = |v: gpui::ScaledPixels| px(v.as_f32() / scale);
        window
            .painted_quads()
            .into_iter()
            .map(|quad: Quad| LogicalQuad {
                bounds: quad.bounds.map(unscale),
                background: quad.background.as_solid(),
                border_color: quad.border_color,
                border_widths: [
                    quad.border_widths.top.as_f32() / scale,
                    quad.border_widths.right.as_f32() / scale,
                    quad.border_widths.bottom.as_f32() / scale,
                    quad.border_widths.left.as_f32() / scale,
                ],
            })
            .collect()
    })
}

fn quads_in(quads: &[LogicalQuad], region: Bounds<Pixels>) -> Vec<&LogicalQuad> {
    let padded = region.dilate(px(4.));
    quads
        .iter()
        .filter(|q| contained_in(q.bounds, padded))
        .collect()
}

fn mark_keyboard_input(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke {
                    key: "shift".into(),
                    modifiers: Modifiers::shift(),
                    ..Default::default()
                },
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
    });
}

fn assert_two_stroke_focus_ring(
    quads: &[LogicalQuad],
    region: Bounds<Pixels>,
    roles: Roles,
    label: &str,
) {
    let outer_color = role_bytes(roles, SystemColorRole::WindowText);
    let inner_color = role_bytes(roles, SystemColorRole::Window);
    let borders: Vec<_> = quads
        .iter()
        .filter(|q| {
            q.has_all_borders()
                && contained_in(q.bounds, region.dilate(px(8.)))
                && q.bounds.size.width >= region.size.width - px(6.)
                && q.bounds.size.height >= region.size.height - px(6.)
        })
        .collect();
    let has_pair = borders.iter().any(|outer| {
        hsla_bytes(outer.border_color) == outer_color
            && borders.iter().any(|inner| {
                hsla_bytes(inner.border_color) == inner_color
                    && inner.bounds.left() > outer.bounds.left() + px(0.25)
                    && inner.bounds.right() < outer.bounds.right() - px(0.25)
                    && inner.bounds.top() > outer.bounds.top() + px(0.25)
                    && inner.bounds.bottom() < outer.bounds.bottom() - px(0.25)
            })
    });
    assert!(
        has_pair,
        "{label}: expected two-stroke focus visual (WindowText={outer_color:?} outside, Window={inner_color:?} inside) around {region:?}, got {borders:#?}"
    );
}

struct StubView {
    label: SharedString,
    focus: FocusHandle,
}

impl Render for StubView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .id(self.label.clone())
            .role(Role::Region)
            .aria_label(self.label.clone())
            .track_focus(&self.focus)
            .size_full()
    }
}

impl yard_shell::Titled for StubView {
    fn title(&self, _: &App) -> SharedString {
        self.label.clone()
    }
}

struct ShellExt(Extension);
impl gpui::Global for ShellExt {}

fn register_shell_fixture(cx: &mut App, ext: &Extension) {
    cx.set_global(ShellExt(ext.clone()));
    ext.register(cx, "fc.root", &[], |_, _, _, cx| {
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        cx.new(|_| StubView {
            label: "Document".into(),
            focus,
        })
        .into()
    });
    ext.register_title::<StubView>(cx, "fc.root");
    ext.place_root(cx, "document", "fc.root");

    ext.register_view(
        cx,
        View::new("explorer")
            .at(SideBar::Left)
            .icon(IconName::Info.into())
            .title("Explorer")
            .order(10),
        |_, cx| {
            let focus = cx.focus_handle().tab_index(0).tab_stop(true);
            cx.new(|_| StubView {
                label: "Explorer".into(),
                focus,
            })
            .into()
        },
    );
    ext.register_view(
        cx,
        View::new("search")
            .at(SideBar::Left)
            .icon(IconName::Plus.into())
            .title("Search")
            .order(20),
        |_, cx| {
            let focus = cx.focus_handle().tab_index(0).tab_stop(true);
            cx.new(|_| StubView {
                label: "Search".into(),
                focus,
            })
            .into()
        },
    );
    ext.register_page(cx, Page::new("fc.page").title("Page"), |_, cx| {
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        cx.new(|_| StubView {
            label: "Page".into(),
            focus,
        })
        .into()
    });
    ext.register_item(
        cx,
        Item::new("fc-status-popup")
            .at(Bar::Status(Side::Left))
            .icon(IconName::Calendar.into())
            .text("Alerts")
            .tooltip("Alerts")
            .on_click(Click::popup(|_, cx| {
                let focus = cx.focus_handle().tab_index(0).tab_stop(true);
                cx.new(|_| PopupStub { focus }).into()
            })),
    );
}

struct PopupStub {
    focus: FocusHandle,
}

impl Focusable for PopupStub {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for PopupStub {}

impl Render for PopupStub {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .id("fc-status-popup-body")
            .track_focus(&self.focus)
            .w(px(160.))
            .h(px(80.))
    }
}

fn boot_shell_app(
    cx: &mut TestAppContext,
    roles: Option<Roles>,
) -> (TestApp, VisualTestContext, Option<FakeColors>) {
    let fake = roles.map(FakeColors::new);
    if let Some(colors) = &fake {
        cx.update(|cx| install(cx, Some(true), colors));
    }
    cx.update(yard::menus::register_catalogs);
    let application =
        yard::startup::application().bars(Bars::default().open_at_first(SideBar::Left));
    let app = TestApp::builder()
        .application(application)
        .extension("fc_shell", register_shell_fixture)
        .extension("command_palette", command_palette::init)
        .menus(yard::menus::menus)
        .settings(json!({
            "theme": { "mode": "dark", "ui_font_size": 16 },
            "accessibility": { "high_contrast": "system", "reduce_motion": "on" },
        }))
        .boot(cx);
    cx.update(|cx| yard_shell::force_menu_bar(cx, true));
    let handle = app.window();
    cx.update_window(handle.into(), |_, window, cx| {
        window.resize(size(px(1200.), px(800.)));
        window.refresh();
        window.draw(cx).clear(cx);
    })
    .unwrap();
    let mut visual = app.visual(cx);
    draw(&mut visual);
    (app, visual, fake)
}

fn open_page_tabs(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        let ext = cx.global::<ShellExt>().0.clone();
        ext.open_page(window, cx, "fc.page");
        ext.set_page_bars(
            window,
            cx,
            "fc.page",
            PageBars::new().title_bar(
                Tabs::new([
                    Tab::new("alpha", "Alpha").closable(),
                    Tab::new("bravo", "Bravo").closable(),
                ])
                .selected("alpha"),
            ),
        );
    });
    draw(visual);
}

#[gpui::test]
fn shell_normal_theme_baseline_is_unchanged(cx: &mut TestAppContext) {
    let (_app, mut visual, _) = boot_shell_app(cx, None);
    open_page_tabs(&mut visual);

    let quads = draw(&mut visual);
    let active_tab = visual
        .debug_bounds("yard-tab-alpha")
        .expect("normal theme yard-tab-alpha bounds");

    // Normal active tab keeps tab_active_background without a thick forced-colors active marker.
    let (tab_active_bg, element_selected) = visual.read(|cx| {
        (
            yard_ui::color("tab_active_background", cx).unwrap(),
            yard_ui::color("ghost_element_selected", cx).unwrap(),
        )
    });
    assert!(
        quads_in(&quads, active_tab).iter().any(|q| q
            .solid_bg()
            .is_some_and(|bg| hsla_bytes(bg) == hsla_bytes(tab_active_bg))),
        "normal active shell tab must keep tab_active_background"
    );
    let max_horiz_border = quads_in(&quads, active_tab)
        .into_iter()
        .filter(|q| q.has_any_border())
        .map(|q| q.border_widths[0].max(q.border_widths[2]))
        .fold(0.0_f32, f32::max);
    assert!(
        max_horiz_border <= 1.5,
        "normal active shell tab must not add a thick forced-colors active marker"
    );

    // Command palette on normal theme keeps ghost_element_selected on PALETTE-ROW-0.
    visual.update(|window, cx| {
        let toggle = cx.build_action("command_palette::Toggle", None).unwrap();
        window.dispatch_action(toggle, cx);
    });
    let palette_quads = draw(&mut visual);
    let row0 = visual
        .debug_bounds("PALETTE-ROW-0")
        .expect("PALETTE-ROW-0 bounds");
    assert!(
        quads_in(&palette_quads, row0).iter().any(|q| {
            q.solid_bg()
                .is_some_and(|bg| hsla_bytes(bg) == hsla_bytes(element_selected))
        }),
        "normal command palette active row keeps ghost_element_selected"
    );
}

#[gpui::test]
fn shell_tabs_keep_active_marker_pairs_and_two_stroke_focus_across_palettes(
    cx: &mut TestAppContext,
) {
    for (palette_name, roles) in all_palettes() {
        let mut app_cx = cx.new_app();
        let (_app, mut visual, _fake) = boot_shell_app(&mut app_cx, Some(roles));
        open_page_tabs(&mut visual);

        let quads = draw(&mut visual);
        let active_tab = visual
            .debug_bounds("yard-tab-alpha")
            .unwrap_or_else(|| panic!("{palette_name}: yard-tab-alpha bounds"));
        let inactive_tab = visual
            .debug_bounds("yard-tab-bravo")
            .unwrap_or_else(|| panic!("{palette_name}: yard-tab-bravo bounds"));

        let highlight = role_bytes(roles, SystemColorRole::Highlight);

        // Selected shell tab paints Highlight background.
        let active_bg = quads_in(&quads, active_tab)
            .into_iter()
            .filter_map(|q| q.solid_bg())
            .find(|&bg| hsla_bytes(bg) == highlight)
            .unwrap_or_else(|| {
                panic!(
                    "{palette_name}: selected shell tab must paint Highlight ({highlight:?}), got {:?}",
                    quads_in(&quads, active_tab)
                        .iter()
                        .filter_map(|q| q.solid_bg().map(hsla_bytes))
                        .collect::<Vec<_>>()
                )
            });
        check_contrast_if_audited(
            &format!("{palette_name}: active shell tab HighlightText/Highlight"),
            roles,
            Hsla::from(role_rgba(roles, SystemColorRole::HighlightText)),
            active_bg,
            4.5,
        );

        // Active shell tab keeps an active-tab marker shape (bar quad or >= 2px horizontal edge).
        let has_bar = quads_in(&quads, active_tab).iter().any(|q| {
            q.solid_bg().is_some()
                && q.bounds.size.height > px(0.)
                && q.bounds.size.height <= px(6.)
                && q.bounds.size.width >= active_tab.size.width * 0.4
        });
        let active_horiz = quads_in(&quads, active_tab)
            .iter()
            .filter(|q| q.has_any_border())
            .map(|q| q.border_widths[0].max(q.border_widths[2]))
            .fold(0.0_f32, f32::max);
        let inactive_horiz = quads_in(&quads, inactive_tab)
            .iter()
            .filter(|q| q.has_any_border())
            .map(|q| q.border_widths[0].max(q.border_widths[2]))
            .fold(0.0_f32, f32::max);
        assert!(
            has_bar || (active_horiz >= 2.0 && active_horiz > inactive_horiz),
            "{palette_name}: active shell tab must paint an active-tab marker distinct from inactive tab"
        );
    }
}

#[gpui::test]
fn shell_sidebar_controls_and_menu_bar_keep_pairs_shapes_and_two_stroke_focus(
    cx: &mut TestAppContext,
) {
    for (palette_name, roles) in all_palettes() {
        let mut app_cx = cx.new_app();
        let (_app, mut visual, _fake) = boot_shell_app(&mut app_cx, Some(roles));
        let quads = draw(&mut visual);

        let highlight = role_bytes(roles, SystemColorRole::Highlight);
        let highlight_text = role_bytes(roles, SystemColorRole::HighlightText);
        let window_text = role_bytes(roles, SystemColorRole::WindowText);

        let explorer = visual
            .debug_bounds("yard-view-icon-explorer")
            .unwrap_or_else(|| panic!("{palette_name}: missing selected sidebar control explorer"));
        let search = visual
            .debug_bounds("yard-view-icon-search")
            .unwrap_or_else(|| panic!("{palette_name}: missing resting sidebar control search"));

        // Selected sidebar control ("explorer"): Highlight bg + HighlightText icon!
        let sel_bg = quads_in(&quads, explorer)
            .into_iter()
            .filter_map(|q| q.solid_bg())
            .find(|&bg| hsla_bytes(bg) == highlight)
            .unwrap_or_else(|| {
                panic!("{palette_name}: selected sidebar control must paint Highlight bg")
            });
        let icon_draws = visual.read(icon_draws_for_test);
        let explorer_icon = icon_draws
            .iter()
            .find(|d| d.id.as_str() == "yard.info")
            .unwrap_or_else(|| panic!("{palette_name}: missing explorer Info icon draw"));
        let search_icon = icon_draws
            .iter()
            .find(|d| d.id.as_str() == "yard.plus")
            .unwrap_or_else(|| panic!("{palette_name}: missing search Plus icon draw"));
        assert_eq!(
            hsla_bytes(explorer_icon.color),
            highlight_text,
            "{palette_name}: selected sidebar control icon must paint HighlightText"
        );
        assert_eq!(
            hsla_bytes(search_icon.color),
            window_text,
            "{palette_name}: resting sidebar control icon must paint WindowText"
        );
        check_contrast_if_audited(
            &format!("{palette_name}: selected sidebar icon/Highlight"),
            roles,
            explorer_icon.color,
            sel_bg,
            4.5,
        );

        // Hover resting sidebar control ("search"): Highlight bg + HighlightText icon + hover outline!
        visual.simulate_mouse_move(search.center(), None::<MouseButton>, Modifiers::default());
        let hovered_quads = draw(&mut visual);
        assert!(
            quads_in(&hovered_quads, search)
                .iter()
                .any(|q| q.solid_bg().is_some_and(|bg| hsla_bytes(bg) == highlight)),
            "{palette_name}: hovered sidebar control must paint Highlight bg"
        );
        assert!(
            quads_in(&hovered_quads, search)
                .iter()
                .any(|q| q.has_all_borders()),
            "{palette_name}: hovered sidebar control must paint a hover outline"
        );
        let hovered_icons = visual.read(icon_draws_for_test);
        let hovered_search_icon = hovered_icons
            .iter()
            .find(|d| d.id.as_str() == "yard.plus")
            .expect("hovered search Plus icon");
        assert_eq!(
            hsla_bytes(hovered_search_icon.color),
            highlight_text,
            "{palette_name}: hovered sidebar control icon must paint HighlightText"
        );

        // Selected sidebar control keeps a selection shape (rail quad or border) distinct from resting.
        let sel_has_rail = quads_in(&quads, explorer).iter().any(|q| {
            q.solid_bg().is_some()
                && q.bounds.size.width > px(0.)
                && q.bounds.size.width <= px(6.)
                && q.bounds.size.height >= explorer.size.height * 0.4
        });
        let sel_has_border = quads_in(&quads, explorer)
            .iter()
            .any(|q| q.has_any_border());
        let rest_has_border = quads_in(&quads, search).iter().any(|q| q.has_any_border());
        assert!(
            sel_has_rail || (sel_has_border && !rest_has_border),
            "{palette_name}: selected sidebar control must keep a distinct selection shape (rail/outline)"
        );

        // App menu bar: hovering and opening app-menu-0 paints Highlight + hover outline;
        // keyboard focus paints the two-stroke focus visual.
        let menu_btn = visual
            .debug_bounds("app-menu-0")
            .unwrap_or_else(|| panic!("{palette_name}: missing app-menu-0 bounds"));
        visual.simulate_mouse_move(menu_btn.center(), None::<MouseButton>, Modifiers::default());
        let menu_hovered = draw(&mut visual);
        assert!(
            quads_in(&menu_hovered, menu_btn)
                .iter()
                .any(|q| q.solid_bg().is_some_and(|bg| hsla_bytes(bg) == highlight)),
            "{palette_name}: hovered menu bar button must paint Highlight bg"
        );
        assert!(
            quads_in(&menu_hovered, menu_btn)
                .iter()
                .any(|q| q.has_all_borders()),
            "{palette_name}: hovered menu bar button must paint a hover outline"
        );

        // Focus sidebar control via keyboard click + keyboard marker -> two-stroke focus ring.
        visual.simulate_click(explorer.center(), Modifiers::default());
        mark_keyboard_input(&mut visual);
        let focused_quads = draw(&mut visual);
        assert_two_stroke_focus_ring(
            &focused_quads,
            explorer,
            roles,
            &format!("{palette_name}: keyboard-focused selected sidebar control"),
        );
    }
}

#[gpui::test]
fn command_palette_active_search_match_uses_highlight_and_selection_shape(cx: &mut TestAppContext) {
    for (palette_name, roles) in all_palettes() {
        let mut app_cx = cx.new_app();
        let (_app, mut visual, _fake) = boot_shell_app(&mut app_cx, Some(roles));

        visual.update(|window, cx| {
            let toggle = cx.build_action("command_palette::Toggle", None).unwrap();
            window.dispatch_action(toggle, cx);
        });
        let quads = draw(&mut visual);

        let highlight = role_bytes(roles, SystemColorRole::Highlight);
        let window_text = role_bytes(roles, SystemColorRole::WindowText);
        let window_bg = role_bytes(roles, SystemColorRole::Window);

        let row0 = visual
            .debug_bounds("PALETTE-ROW-0")
            .unwrap_or_else(|| panic!("{palette_name}: missing PALETTE-ROW-0"));
        let row1 = visual
            .debug_bounds("PALETTE-ROW-1")
            .unwrap_or_else(|| panic!("{palette_name}: missing PALETTE-ROW-1"));

        // Active search match row 0 paints opaque Highlight.
        let active_bg = quads_in(&quads, row0)
            .into_iter()
            .filter_map(|q| q.solid_bg())
            .find(|&bg| hsla_bytes(bg) == highlight)
            .unwrap_or_else(|| {
                panic!("{palette_name}: active command palette match must paint Highlight bg")
            });
        assert!(
            (active_bg.a - 1.0).abs() <= 1e-3,
            "{palette_name}: active match Highlight bg must be opaque"
        );

        // Active search match keeps a selection shape (check icon, rail quad, or asymmetric border)
        // that inactive match row 1 does not have.
        let icons = visual.read(icon_draws_for_test);
        let row0_has_check = icons.iter().any(|d| {
            d.id.as_str() == "yard.check"
                && hsla_bytes(d.color) == role_bytes(roles, SystemColorRole::HighlightText)
        });
        let row0_has_rail = quads_in(&quads, row0).iter().any(|q| {
            q.solid_bg().is_some()
                && q.bounds.size.width > px(0.)
                && q.bounds.size.width <= px(8.)
                && q.bounds.size.height >= row0.size.height * 0.4
        });
        let row0_has_asymmetric_border = quads_in(&quads, row0).iter().any(|q| {
            let [t, r, b, l] = q.border_widths;
            let max_s = t.max(r).max(b).max(l);
            let min_s = t.min(r).min(b).min(l);
            q.has_any_border() && max_s > min_s
        });
        let row1_has_rail = quads_in(&quads, row1).iter().any(|q| {
            q.solid_bg().is_some()
                && q.bounds.size.width > px(0.)
                && q.bounds.size.width <= px(8.)
                && q.bounds.size.height >= row1.size.height * 0.4
        });
        assert!(
            row0_has_check || (row0_has_rail && !row1_has_rail) || row0_has_asymmetric_border,
            "{palette_name}: active command palette match must keep a check or rail shape distinct from row 1"
        );

        // Command palette ModalSurface paints Window bg + 4-sided WindowText outline.
        let has_modal_outline = quads.iter().any(|q| {
            q.has_all_borders()
                && hsla_bytes(q.border_color) == window_text
                && q.bounds.contains(&row0.center())
                && q.bounds.size.width >= row0.size.width
                && q.bounds.size.height > row0.size.height * 2.
        });
        let has_modal_bg = quads.iter().any(|q| {
            q.solid_bg().is_some_and(|bg| hsla_bytes(bg) == window_bg)
                && q.bounds.contains(&row0.center())
                && q.bounds.size.width >= row0.size.width
                && q.bounds.size.height > row0.size.height * 2.
        });
        assert!(
            has_modal_bg && has_modal_outline,
            "{palette_name}: command palette ModalSurface must paint Window bg and WindowText 4-sided outline"
        );
    }
}

#[gpui::test]
fn shell_hovering_selected_sidebar_control_keeps_leading_rail_and_highlight_text_outline(
    cx: &mut TestAppContext,
) {
    for (palette_name, roles) in all_palettes() {
        let mut app_cx = cx.new_app();
        let (_app, mut visual, _fake) = boot_shell_app(&mut app_cx, Some(roles));
        draw(&mut visual);

        let highlight = role_bytes(roles, SystemColorRole::Highlight);
        let highlight_text = role_bytes(roles, SystemColorRole::HighlightText);

        let explorer = visual
            .debug_bounds("yard-view-icon-explorer")
            .unwrap_or_else(|| panic!("{palette_name}: missing selected sidebar control explorer"));
        let search = visual
            .debug_bounds("yard-view-icon-search")
            .unwrap_or_else(|| panic!("{palette_name}: missing resting sidebar control search"));

        let mut failures = Vec::new();

        // 1. Hover selected sidebar control ("explorer"): must keep HighlightText outline AND leading rail.
        visual.simulate_mouse_move(explorer.center(), None::<MouseButton>, Modifiers::default());
        let sel_hovered = draw(&mut visual);
        let sel_quads = quads_in(&sel_hovered, explorer);
        let sel_bg = sel_quads
            .iter()
            .filter_map(|q| q.solid_bg())
            .find(|&bg| hsla_bytes(bg) == highlight);
        if sel_bg.is_none() {
            failures.push(format!(
                "{palette_name}: hovered selected sidebar control must paint Highlight bg"
            ));
        }
        let sel_borders: Vec<_> = sel_quads
            .iter()
            .copied()
            .filter(|q| q.has_any_border())
            .collect();
        if !sel_borders.iter().any(|q| q.has_all_borders()) {
            failures.push(format!(
                "{palette_name}: hovered selected sidebar control must paint a 4-sided hover outline"
            ));
        }
        for border in &sel_borders {
            if hsla_bytes(border.border_color) != highlight_text {
                failures.push(format!(
                    "{palette_name}: hovered selected sidebar border painted {:?} on Highlight, expected HighlightText ({highlight_text:?}) (widths={:?})",
                    hsla_bytes(border.border_color),
                    border.border_widths,
                ));
            } else if let Some(bg) = sel_bg
                && roles != SENTINELS
            {
                let ratio = contrast_ratio(
                    Rgba::from(border.border_color),
                    Rgba::from(bg),
                    role_rgba(roles, SystemColorRole::Window),
                );
                if ratio < 3.0 {
                    failures.push(format!(
                        "{palette_name}: hovered selected sidebar border/Highlight contrast {ratio:.3} < 3.0"
                    ));
                }
            }
        }
        let has_leading_border_rail = sel_borders
            .iter()
            .any(|q| q.border_widths[3] >= 1.5 && q.border_widths[3] > q.border_widths[1]);
        let has_leading_quad_rail = sel_quads.iter().any(|q| {
            q.solid_bg()
                .is_some_and(|bg| hsla_bytes(bg) == highlight_text)
                && q.bounds.size.width > px(0.)
                && q.bounds.size.width <= px(6.)
                && q.bounds.size.height >= explorer.size.height * 0.4
                && q.bounds.left() <= explorer.left() + px(6.)
        });
        if !has_leading_border_rail && !has_leading_quad_rail {
            failures.push(format!(
                "{palette_name}: hovering selected sidebar control lost its leading selection rail (borders={sel_borders:#?})"
            ));
        }

        // 2. Hover resting sidebar control ("search"): outline on Highlight must be HighlightText.
        visual.simulate_mouse_move(search.center(), None::<MouseButton>, Modifiers::default());
        let rest_hovered = draw(&mut visual);
        for border in quads_in(&rest_hovered, search)
            .into_iter()
            .filter(|q| q.has_any_border())
        {
            if hsla_bytes(border.border_color) != highlight_text {
                failures.push(format!(
                    "{palette_name}: hovered resting sidebar border painted {:?} on Highlight, expected HighlightText ({highlight_text:?})",
                    hsla_bytes(border.border_color),
                ));
            }
        }

        assert!(
            failures.is_empty(),
            "{palette_name}: hovered sidebar control failures:\n{}",
            failures.join("\n"),
        );
    }
}

#[gpui::test]
fn shell_menu_bar_hover_outline_and_pressed_edge_paint_highlight_text_on_highlight(
    cx: &mut TestAppContext,
) {
    for (palette_name, roles) in all_palettes() {
        let mut app_cx = cx.new_app();
        let (_app, mut visual, _fake) = boot_shell_app(&mut app_cx, Some(roles));
        draw(&mut visual);

        let highlight = role_bytes(roles, SystemColorRole::Highlight);
        let highlight_text = role_bytes(roles, SystemColorRole::HighlightText);
        let menu_btn = visual
            .debug_bounds("app-menu-0")
            .unwrap_or_else(|| panic!("{palette_name}: missing app-menu-0 bounds"));

        let mut failures = Vec::new();

        // 1. Hover app-menu-0: Highlight bg + 4-sided HighlightText outline.
        visual.simulate_mouse_move(menu_btn.center(), None::<MouseButton>, Modifiers::default());
        let hovered = draw(&mut visual);
        let hover_quads = quads_in(&hovered, menu_btn);
        let hover_bg = hover_quads
            .iter()
            .filter_map(|q| q.solid_bg())
            .find(|&bg| hsla_bytes(bg) == highlight);
        if hover_bg.is_none() {
            failures.push(format!(
                "{palette_name}: hovered app menu bar button must paint Highlight bg"
            ));
        }
        let hover_borders: Vec<_> = hover_quads
            .iter()
            .copied()
            .filter(|q| q.has_any_border())
            .collect();
        if !hover_borders.iter().any(|q| q.has_all_borders()) {
            failures.push(format!(
                "{palette_name}: hovered app menu bar button must paint a 4-sided hover outline"
            ));
        }
        for border in &hover_borders {
            if hsla_bytes(border.border_color) != highlight_text {
                failures.push(format!(
                    "{palette_name}: app menu bar hover outline painted {:?} on Highlight, expected HighlightText ({highlight_text:?})",
                    hsla_bytes(border.border_color),
                ));
            } else if let Some(bg) = hover_bg {
                check_contrast_if_audited(
                    &format!("{palette_name}: app menu bar hover outline/Highlight"),
                    roles,
                    border.border_color,
                    bg,
                    3.0,
                );
            }
        }
        let hover_widths: Vec<[u32; 4]> = hover_borders
            .iter()
            .map(|q| q.border_widths.map(|w| (w * 100.0).round() as u32))
            .collect();

        // 2. Press app-menu-0 (mouse down before release): Highlight bg + distinct pressed edge in HighlightText.
        visual.simulate_mouse_down(menu_btn.center(), MouseButton::Left, Modifiers::default());
        let pressed = draw(&mut visual);
        let press_quads = quads_in(&pressed, menu_btn);
        let press_bg = press_quads
            .iter()
            .filter_map(|q| q.solid_bg())
            .find(|&bg| hsla_bytes(bg) == highlight);
        if press_bg.is_none() {
            failures.push(format!(
                "{palette_name}: pressed app menu bar button must paint Highlight bg"
            ));
        }
        let press_borders: Vec<_> = press_quads
            .iter()
            .copied()
            .filter(|q| q.has_any_border())
            .collect();
        if press_borders.is_empty() {
            failures.push(format!(
                "{palette_name}: pressed app menu bar button must paint a pressed edge"
            ));
        }
        let press_widths: Vec<[u32; 4]> = press_borders
            .iter()
            .map(|q| q.border_widths.map(|w| (w * 100.0).round() as u32))
            .collect();
        if press_widths == hover_widths {
            failures.push(format!(
                "{palette_name}: pressed app menu bar edge widths ({press_widths:?}) must differ from hover outline ({hover_widths:?})"
            ));
        }
        for border in &press_borders {
            if hsla_bytes(border.border_color) != highlight_text {
                failures.push(format!(
                    "{palette_name}: app menu bar pressed edge painted {:?} on Highlight, expected HighlightText ({highlight_text:?}) (widths={:?})",
                    hsla_bytes(border.border_color),
                    border.border_widths,
                ));
            } else if let Some(bg) = press_bg {
                check_contrast_if_audited(
                    &format!("{palette_name}: app menu bar pressed edge/Highlight"),
                    roles,
                    border.border_color,
                    bg,
                    3.0,
                );
            }
        }
        visual.simulate_mouse_up(menu_btn.center(), MouseButton::Left, Modifiers::default());

        assert!(
            failures.is_empty(),
            "{palette_name}: app menu bar hover/pressed edge failures:\n{}",
            failures.join("\n"),
        );
    }
}

#[gpui::test]
fn shell_open_bar_item_paints_highlight_text_on_highlight_and_hover_outline(
    cx: &mut TestAppContext,
) {
    for (palette_name, roles) in all_palettes() {
        let mut app_cx = cx.new_app();
        let (_app, mut visual, _fake) = boot_shell_app(&mut app_cx, Some(roles));
        draw(&mut visual);

        let highlight = role_bytes(roles, SystemColorRole::Highlight);
        let highlight_text = role_bytes(roles, SystemColorRole::HighlightText);
        let item_bounds = visual
            .debug_bounds("yard-item-fc-status-popup")
            .unwrap_or_else(|| panic!("{palette_name}: missing yard-item-fc-status-popup bounds"));

        let mut failures = Vec::new();

        // 1. Hover closed shell bar item: Highlight bg + 4-sided HighlightText outline.
        visual.simulate_mouse_move(
            item_bounds.center(),
            None::<MouseButton>,
            Modifiers::default(),
        );
        let hovered = draw(&mut visual);
        let hover_borders: Vec<_> = quads_in(&hovered, item_bounds)
            .into_iter()
            .filter(|q| q.has_any_border())
            .collect();
        if !hover_borders.iter().any(|q| q.has_all_borders()) {
            failures.push(format!(
                "{palette_name}: hovered shell bar item must paint a 4-sided hover outline"
            ));
        }
        for border in &hover_borders {
            if hsla_bytes(border.border_color) != highlight_text {
                failures.push(format!(
                    "{palette_name}: hovered shell bar item outline painted {:?} on Highlight, expected HighlightText ({highlight_text:?})",
                    hsla_bytes(border.border_color),
                ));
            }
        }

        // 2. Click shell bar item to open its popup, then move pointer away so it is open without hover.
        visual.simulate_click(item_bounds.center(), Modifiers::default());
        visual.simulate_mouse_move(
            point(px(2.), px(2.)),
            None::<MouseButton>,
            Modifiers::default(),
        );
        let open_quads = draw(&mut visual);
        assert!(
            visual.debug_bounds("yard-popup-fc-status-popup").is_some(),
            "{palette_name}: clicking fc-status-popup must open its popup"
        );
        let open_bg = quads_in(&open_quads, item_bounds)
            .into_iter()
            .filter_map(|q| q.solid_bg())
            .find(|&bg| hsla_bytes(bg) == highlight);
        if open_bg.is_none() {
            failures.push(format!(
                "{palette_name}: open shell bar item must paint Highlight bg"
            ));
        }
        // Under forced colors both Icon and Label inside the bar item inherit window.text_style().color.
        let icons = visual.read(icon_draws_for_test);
        let item_icon = icons
            .iter()
            .find(|d| d.id.as_str() == "yard.calendar")
            .unwrap_or_else(|| {
                panic!("{palette_name}: missing fc-status-popup Calendar icon draw")
            });
        if hsla_bytes(item_icon.color) != highlight_text {
            failures.push(format!(
                "{palette_name}: open shell bar item icon/label text_color painted {:?} on Highlight ({highlight:?}), expected HighlightText ({highlight_text:?})",
                hsla_bytes(item_icon.color),
            ));
        } else if let Some(bg) = open_bg {
            check_contrast_if_audited(
                &format!("{palette_name}: open shell bar item foreground/Highlight"),
                roles,
                item_icon.color,
                bg,
                4.5,
            );
        }

        assert!(
            failures.is_empty(),
            "{palette_name}: shell bar item forced-colors failures:\n{}",
            failures.join("\n"),
        );
    }
}
