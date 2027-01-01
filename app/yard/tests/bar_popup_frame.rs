#[cfg(feature = "dev")]
#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
mod forced_colors_support;
#[path = "../../../crates/yard_ui/tests/support/outline.rs"]
mod outline;
#[path = "../../../crates/yard_ui/tests/support/quads.rs"]
mod quads;
#[cfg(feature = "dev")]
mod window_bars_support;

use forced_colors_support::{FakeColors, SENTINELS, install};
use gpui::{
    App, AppContext, Bounds, Context, DismissEvent, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyUpEvent, Keystroke, ParentElement, Pixels, Render, Size,
    Styled, Window, div, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yard_app::{Bar, Bars, Click, Item, PopupView, Side};
use yard_shell::{Extension, Shell};

yard_test::install_before_main!();

#[derive(Clone, Default)]
struct RecordShadows {
    shadows: Rc<RefCell<Vec<gpui::Shadow>>>,
    atlas: std::sync::Arc<gpui::HeadlessAtlas>,
}

impl gpui::PlatformHeadlessRenderer for RecordShadows {
    fn render_scene_to_image(
        &mut self,
        scene: &gpui::Scene,
        _: Size<gpui::DevicePixels>,
    ) -> gpui::Result<gpui::BgraImage> {
        self.shadows.replace(scene.shadows.clone());
        gpui::BgraImage::from_bgra(1, 1, vec![0; 4])
    }

    fn render_scene(&mut self, _: &gpui::Scene, _: Size<gpui::DevicePixels>) -> gpui::Result<()> {
        Ok(())
    }

    fn sprite_atlas(&self) -> std::sync::Arc<dyn gpui::PlatformAtlas> {
        self.atlas.clone()
    }
}

struct BarePopup {
    focus: FocusHandle,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl EventEmitter<DismissEvent> for BarePopup {}

impl Focusable for BarePopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for BarePopup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let bounds = self.bounds.clone();
        div()
            .id("forced-colors-bare-popup")
            .track_focus(&self.focus)
            .relative()
            .w(px(180.))
            .h(px(90.))
            .flex_shrink_0()
            .child(
                gpui::canvas(
                    move |rect, _, _| {
                        bounds.set(Some(rect));
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
    }
}

struct PlainBody(FocusHandle);

impl Render for PlainBody {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().track_focus(&self.0)
    }
}

fn draw_with_shadows(window: &mut Window, cx: &mut App) {
    window.refresh();
    window.draw(cx).clear(cx);
    window.render_to_image().unwrap();
}

fn shadows_overlapping(
    recorder: &RecordShadows,
    surface_bounds: Bounds<gpui::ScaledPixels>,
) -> Vec<gpui::Shadow> {
    recorder
        .shadows
        .borrow()
        .iter()
        .filter(|shadow| {
            let outer = shadow.shape_bounds;
            outer.left() <= surface_bounds.right()
                && outer.right() >= surface_bounds.left()
                && outer.top() <= surface_bounds.bottom()
                && outer.bottom() >= surface_bounds.top()
                && (outer.left() - surface_bounds.left()).as_f32().abs() <= 20.
                && (outer.top() - surface_bounds.top()).as_f32().abs() <= 20.
                && (outer.size.width - surface_bounds.size.width)
                    .as_f32()
                    .abs()
                    <= 2.
                && (outer.size.height - surface_bounds.size.height)
                    .as_f32()
                    .abs()
                    <= 2.
        })
        .cloned()
        .collect()
}

fn dispatch_key(window: &mut Window, cx: &mut App, key: &'static str) {
    window.dispatch_event(
        gpui::PlatformInput::KeyDown(gpui::KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held: false,
            prefer_character_input: false,
        }),
        cx,
    );
    window.dispatch_event(
        gpui::PlatformInput::KeyUp(KeyUpEvent {
            keystroke: Keystroke::parse(key).unwrap(),
        }),
        cx,
    );
}

fn open_bar_popup_by_keyboard(window: &mut Window, cx: &mut App, body_focus: &FocusHandle) {
    body_focus.focus(window, cx);
    draw_with_shadows(window, cx);
    dispatch_key(window, cx, "f6");
    draw_with_shadows(window, cx);
    assert_ne!(
        window.focused(cx).as_ref(),
        Some(body_focus),
        "FocusNextRegion must move focus onto the status bar item"
    );
    dispatch_key(window, cx, "enter");
    draw_with_shadows(window, cx);
}

struct TestHome(std::path::PathBuf);

impl TestHome {
    fn new() -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "yard-bar-popup-frame-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        // Best-effort cleanup of the temporary test profile directory.
        std::fs::remove_dir_all(&self.0).ok();
    }
}

type PopupFactory = Rc<dyn Fn(&mut App) -> PopupView>;

struct ForcedProbe {
    focus: FocusHandle,
    popup: PopupFactory,
}

impl gpui::Global for ForcedProbe {}

fn register_forced_probe(cx: &mut App, ext: &Extension) {
    let probe = cx.global::<ForcedProbe>();
    let body_focus = probe.focus.clone();
    let popup = probe.popup.clone();
    ext.register(cx, "forced-frame-probe.body", &[], move |_, _, _, cx| {
        let focus = body_focus.clone();
        cx.new(|_| PlainBody(focus)).into()
    });
    ext.place_root(cx, "root", "forced-frame-probe.body");
    ext.register_item(
        cx,
        Item::new("forced-bare-popup")
            .at(Bar::Status(Side::Left))
            .text("Details")
            .on_click(Click::popup(move |_, cx| popup(cx))),
    );
}

struct ForcedShell {
    cx: gpui::HeadlessAppContext,
    window: gpui::WindowHandle<Shell>,
    recorder: RecordShadows,
    _home: TestHome,
}

/// Opens the sample application in forced colours with a status bar item
/// whose popup `popup` builds, and opens that popup from the keyboard.
fn open_forced_popup(
    viewport: Size<Pixels>,
    popup: impl Fn(&mut App) -> PopupView + 'static,
) -> ForcedShell {
    let home = TestHome::new();
    let paths = yard_paths::Paths::under(&home.0);
    let settings_file = paths.settings_file();
    std::fs::create_dir_all(settings_file.parent().unwrap()).unwrap();
    std::fs::write(
        &settings_file,
        r#"{"theme":{"mode":"dark","ui_font_size":16},"accessibility":{"high_contrast":"system","reduce_motion":"on"}}"#,
    )
    .unwrap();
    let recorder = RecordShadows::default();
    let capture_shadows = recorder.clone();
    let mut cx = gpui::HeadlessAppContext::with_platform(
        std::sync::Arc::new(gpui::NoopTextSystem),
        std::sync::Arc::new(()),
        move || Ok(Some(Box::new(capture_shadows.clone()))),
    );
    let popup: PopupFactory = Rc::new(popup);
    let body_focus = cx.update(|cx| {
        let colors = FakeColors::new(SENTINELS);
        install(cx, Some(true), &colors);
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        cx.set_global(ForcedProbe {
            focus: focus.clone(),
            popup,
        });
        let open_urls = RefCell::new(yard_app::OpenUrls::default());
        yard_app::init(
            cx,
            yard::startup::application().bars(Bars::default()),
            &paths,
            &[("forced-frame-probe", register_forced_probe)],
            |_, _| Vec::new(),
            &open_urls,
        );
        focus
    });
    let window: gpui::WindowHandle<Shell> =
        cx.open_window(viewport, yard_shell::new_shell).unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.activate_window();
        window.set_rem_size(yard_ui::ui_font_size(cx));
        assert!(yard_ui::forced_colors_active(cx));
        open_bar_popup_by_keyboard(window, cx, &body_focus);
    })
    .unwrap();
    ForcedShell {
        cx,
        window,
        recorder,
        _home: home,
    }
}

#[test]
fn bar_item_popup_in_forced_colors_paints_a_text_border_and_no_shadow() {
    let popup_bounds = Rc::new(Cell::new(None));
    let capture = popup_bounds.clone();
    let mut shell = open_forced_popup(size(px(640.), px(420.)), move |cx| {
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let bounds = capture.clone();
        cx.new(|_| BarePopup { focus, bounds }).into()
    });
    let recorder = shell.recorder.clone();
    shell
        .cx
        .update_window(shell.window.into(), |_, window, cx| {
            let content_bounds = popup_bounds.get().expect("popup content bounds");
            let scale = window.scale_factor();
            let expected_background = yard_ui::color("elevated_surface_background", cx).unwrap();
            let expected_border = yard_ui::palette(cx).text;
            let quads = quads::reconstruct_quads(&window.painted_quads());
            let matching_frames: Vec<_> = quads
                .iter()
                .filter_map(|surface| {
                    let logical = surface
                        .bounds
                        .map(|pixel| px(pixel.as_f32() / scale))
                        .inset(px(1.));
                    let close = (logical.origin.x - content_bounds.origin.x).abs() <= px(0.5)
                        && (logical.origin.y - content_bounds.origin.y).abs() <= px(0.5)
                        && (logical.size.width - content_bounds.size.width).abs() <= px(0.5)
                        && (logical.size.height - content_bounds.size.height).abs() <= px(0.5);
                    if !close || surface.background != gpui::Background::from(expected_background) {
                        return None;
                    }
                    let edge = quads.iter().find(|quad| {
                        quad.bounds == surface.bounds && quad.border_color == expected_border
                    })?;
                    Some((surface, edge))
                })
                .collect();
            assert_eq!(
                matching_frames.len(),
                1,
                "forced colors bar item popup must paint one frame with text border"
            );
            let (surface, edge) = matching_frames[0];
            assert_eq!(edge.corner_radii, surface.corner_radii);
            for width in [
                edge.border_widths.top,
                edge.border_widths.right,
                edge.border_widths.bottom,
                edge.border_widths.left,
            ] {
                assert_eq!(width.as_f32() / scale, 1.);
            }
            assert!(
                shadows_overlapping(&recorder, surface.bounds).is_empty(),
                "forced colors bar item popup must not paint a shadow"
            );
        })
        .unwrap();
}

const ROW: f32 = 24.;
const ROWS: usize = 30;
const ROW_WIDTH: f32 = 240.;

struct RowsPopup(FocusHandle);

impl EventEmitter<DismissEvent> for RowsPopup {}

impl Focusable for RowsPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl Render for RowsPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fill = row_color(cx);
        div()
            .id("forced-rows-popup")
            .track_focus(&self.0)
            .w(px(ROW_WIDTH))
            .flex()
            .flex_col()
            .children((0..ROWS).map(|_| div().w_full().h(px(ROW)).flex_shrink_0().bg(fill)))
    }
}

fn row_color(cx: &App) -> gpui::Hsla {
    yard_ui::color("element_selected", cx).expect("element_selected color")
}

fn open_rows_popup(viewport_height: f32) -> ForcedShell {
    open_forced_popup(size(px(640.), px(viewport_height)), |cx| {
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        cx.new(|_| RowsPopup(focus)).into()
    })
}

struct PaintedRows {
    quads: Vec<gpui::Quad>,
    rows: Vec<gpui::Quad>,
    outline: gpui::Quad,
    scale: f32,
}

fn painted_rows(window: &mut Window, cx: &mut App) -> PaintedRows {
    draw_with_shadows(window, cx);
    let quads = window.painted_quads();
    let scale = window.scale_factor();
    let row = row_color(cx);
    let border = yard_ui::palette(cx).text;
    assert_eq!(row.a, 1., "rows must be opaque");
    assert_ne!(row, border, "rows must not share the outline's color");
    let rows: Vec<_> = quads
        .iter()
        .filter(|quad| {
            quad.background.as_solid() == Some(row)
                && quad.bounds.size.height == px(ROW).scale(scale)
                && quad.bounds.size.width == px(ROW_WIDTH).scale(scale)
        })
        .copied()
        .collect();
    assert!(!rows.is_empty(), "the popup's rows must be painted");
    let center = rows[0].content_mask.bounds.center();
    let outlines = outline::outlines_around(&quads, center, border);
    assert_eq!(
        outlines.len(),
        1,
        "the popup must paint one outline around its rows, got {outlines:#?}"
    );
    PaintedRows {
        outline: outlines[0],
        quads,
        rows,
        scale,
    }
}

fn scroll_popup(window: &mut Window, cx: &mut App, painted: &PaintedRows, by: Pixels) {
    let at = painted
        .outline
        .bounds
        .center()
        .map(|value| px(value.as_f32() / painted.scale));
    window.dispatch_event(
        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position: at,
            ..Default::default()
        }),
        cx,
    );
    draw_with_shadows(window, cx);
    window.dispatch_event(
        gpui::PlatformInput::Scroll(gpui::ScrollEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(point(px(0.), -by)),
            ..Default::default()
        }),
        cx,
    );
}

#[test]
fn bar_item_popup_outline_is_one_frame_painted_over_its_scrolled_rows() {
    let mut shell = open_rows_popup(240.);
    shell
        .cx
        .update_window(shell.window.into(), |_, window, cx| {
            let before = painted_rows(window, cx);
            let background = yard_ui::color("elevated_surface_background", cx).unwrap();
            outline::assert_one_frame(&before.quads, &before.outline, background, before.scale);
            outline::assert_outline_on_top(&before.quads, &before.outline, "before scrolling");

            scroll_popup(window, cx, &before, px(ROW / 2.));
            let after = painted_rows(window, cx);
            outline::assert_rows_cut_by_edges(&after.rows, &after.outline);
            outline::assert_outline_on_top(&after.quads, &after.outline, "after scrolling");
        })
        .unwrap();
}

#[test]
fn bar_item_popup_in_a_short_window_keeps_its_outline_inside_and_shows_its_last_row_whole() {
    let mut shell = open_rows_popup(160.);
    shell
        .cx
        .update_window(shell.window.into(), |_, window, cx| {
            let opened = painted_rows(window, cx);
            scroll_popup(window, cx, &opened, px(ROW * ROWS as f32));
            let end = painted_rows(window, cx);
            let (viewport, margin) = (window.viewport_size(), window.rem_size() / 2.);
            let room = Bounds::from_corners(
                point(margin, margin),
                point(viewport.width - margin, viewport.height - margin),
            )
            .scale(end.scale);
            outline::assert_inside_with_last_row_whole(&end.rows, &end.outline, room);
        })
        .unwrap();
}

#[cfg(feature = "dev")]
mod tour_popup {
    use super::{a11y, window_bars_support, *};
    use gpui::{Role, TestAppContext};
    use std::sync::Mutex;

    static TOUR_ENV_LOCK: Mutex<()> = Mutex::new(());

    struct EnvGuard {
        previous: Option<std::ffi::OsString>,
    }

    impl EnvGuard {
        fn set(key: &'static str, value: &'static str) -> Self {
            let previous = std::env::var_os(key);
            // SAFETY: serialized by TOUR_ENV_LOCK inside this integration test binary.
            unsafe { std::env::set_var(key, value) };
            Self { previous }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            // SAFETY: serialized by TOUR_ENV_LOCK inside this integration test binary.
            unsafe {
                match &self.previous {
                    Some(value) => std::env::set_var("WINDOW_BARS_TOUR", value),
                    None => std::env::remove_var("WINDOW_BARS_TOUR"),
                }
            }
        }
    }

    #[gpui::test]
    fn window_bars_tour_popup_lists_its_rows_as_a_named_listbox(cx: &mut TestAppContext) {
        let _lock = TOUR_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _env = EnvGuard::set("WINDOW_BARS_TOUR", "plain");
        let app = yard_test::TestApp::builder()
            .application(yard::startup::application().bars(Bars::default()))
            .extension("window_bars_tour", window_bars_tour::init)
            .settings(serde_json::json!({"theme":{"ui_font_size":16}}))
            .boot(cx);
        window_bars_support::resize(app.window().into(), cx, 1200., 900.);
        let mut visual = app.visual(cx);
        window_bars_support::click(&mut visual, "yard-item-tour-status-left");
        app.draw(cx);
        window_bars_support::bounds(&mut visual, "yard-popup-tour-status-left");

        let tree = a11y::draw_tree(&mut visual);
        let root = a11y::root_id(&tree);
        let listboxes: Vec<_> = a11y::descendants(&tree, root)
            .into_iter()
            .filter(|(_, node)| node.role() == Role::ListBox)
            .collect();
        assert_eq!(
            listboxes.len(),
            1,
            "expected one ListBox in the tour popup, found {}: {:?}",
            listboxes.len(),
            listboxes
                .iter()
                .map(|(_, node)| node.label())
                .collect::<Vec<_>>()
        );
        let (listbox_id, listbox) = listboxes[0];
        assert_eq!(listbox.label(), Some("Recent Files"));
        let options: Vec<_> = a11y::descendants(&tree, listbox_id)
            .into_iter()
            .filter(|(_, node)| node.role() == Role::ListBoxOption)
            .map(|(_, node)| node.label())
            .collect();
        assert_eq!(
            options,
            vec![
                Some("main.rs"),
                Some("shell.rs"),
                Some("items.rs"),
                Some("README.md"),
            ]
        );
    }

    fn check_tour_popup_keyboard(
        cx: &mut TestAppContext,
        trigger: &'static str,
        popup: &'static str,
        title: &str,
        rows: [&str; 2],
        choose: bool,
    ) {
        let _lock = TOUR_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _env = EnvGuard::set("WINDOW_BARS_TOUR", "plain");
        yard_test::capture_trace(|trace| {
            let app = yard_test::TestApp::builder()
                .application(yard::startup::application().bars(Bars::default()))
                .extension("window_bars_tour", window_bars_tour::init)
                .boot(cx);
            window_bars_support::resize(app.window().into(), cx, 1200., 900.);
            let mut visual = app.visual(cx);
            let target = window_bars_support::bounds(&mut visual, trigger);
            let mut reached = false;
            for _ in 0..48 {
                yard_test::press_key(&mut visual, "tab");
                app.draw(cx);
                let tree = a11y::draw_tree(&mut visual);
                let (_, focused) = a11y::focused_node(&tree);
                let scale = visual.update(|window, _| f64::from(window.scale_factor()));
                if focused.role() == Role::Button
                    && focused.bounds().is_some_and(|bounds| {
                        (bounds.x0 / scale - f64::from(f32::from(target.left()))).abs() < 1.
                            && (bounds.y0 / scale - f64::from(f32::from(target.top()))).abs() < 1.
                    })
                {
                    reached = true;
                    break;
                }
            }
            assert!(reached, "Tab reaches {trigger}");
            let item_focus = visual.update(|window, cx| window.focused(cx).unwrap());
            yard_test::press_key(&mut visual, "enter");
            app.draw(cx);
            window_bars_support::bounds(&mut visual, popup);
            let tree = a11y::draw_tree(&mut visual);
            let root = a11y::root_id(&tree);
            let (list, _) = a11y::find_in(&tree, root, Role::ListBox, title);
            for label in rows {
                a11y::find_in(&tree, list, Role::ListBoxOption, label);
            }
            if choose {
                let (_, focused) = a11y::focused_node(&tree);
                assert_eq!(
                    (focused.role(), focused.label()),
                    (Role::ListBoxOption, Some(rows[0])),
                    "{title}: keyboard opening focuses the first row"
                );
                yard_test::press_key(&mut visual, "down");
                app.draw(cx);
                let tree = a11y::draw_tree(&mut visual);
                let (_, focused) = a11y::focused_node(&tree);
                assert_eq!(
                    (focused.role(), focused.label()),
                    (Role::ListBoxOption, Some(rows[1])),
                    "{title}: Down focuses the second row"
                );
                yard_test::press_key(&mut visual, "enter");
            } else {
                yard_test::press_key(&mut visual, "escape");
            }
            app.draw(cx);
            window_bars_support::absent(&mut visual, &[popup]);
            assert_eq!(
                visual.update(|window, cx| window.focused(cx)),
                Some(item_focus)
            );
            if choose {
                let groups: Vec<_> = trace
                    .groups()
                    .into_iter()
                    .filter(|group| group.name == "window-bars-tour-choose")
                    .collect();
                assert_eq!(groups.len(), 1, "Enter chooses exactly one row");
                assert_eq!(groups[0].fields["row"], rows[1]);
            }
        });
    }

    #[gpui::test]
    fn recent_files_popup_rows_accept_keyboard_navigation(cx: &mut TestAppContext) {
        check_tour_popup_keyboard(
            cx,
            "yard-item-tour-status-left",
            "yard-popup-tour-status-left",
            "Recent Files",
            ["main.rs", "shell.rs"],
            true,
        );
    }

    #[gpui::test]
    fn elapsed_popup_rows_accept_keyboard_navigation(cx: &mut TestAppContext) {
        check_tour_popup_keyboard(
            cx,
            "yard-item-tour-status-right",
            "yard-popup-tour-status-right",
            "Elapsed",
            ["Seconds", "Minutes"],
            true,
        );
    }

    #[gpui::test]
    fn recent_files_popup_escape_returns_focus_to_item(cx: &mut TestAppContext) {
        check_tour_popup_keyboard(
            cx,
            "yard-item-tour-status-left",
            "yard-popup-tour-status-left",
            "Recent Files",
            ["main.rs", "shell.rs"],
            false,
        );
    }

    #[gpui::test]
    fn elapsed_popup_escape_returns_focus_to_item(cx: &mut TestAppContext) {
        check_tour_popup_keyboard(
            cx,
            "yard-item-tour-status-right",
            "yard-popup-tour-status-right",
            "Elapsed",
            ["Seconds", "Minutes"],
            false,
        );
    }

    #[test]
    fn window_bars_tour_popup_paints_one_level_two_frame() {
        let _lock = TOUR_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _env = EnvGuard::set("WINDOW_BARS_TOUR", "plain");
        let recorder = RecordShadows::default();
        let capture_shadows = recorder.clone();
        let mut cx = gpui::HeadlessAppContext::with_platform(
            std::sync::Arc::new(gpui::NoopTextSystem),
            std::sync::Arc::new(()),
            move || Ok(Some(Box::new(capture_shadows.clone()))),
        );
        let body_focus = cx.update(|cx| {
            yard_ui::init(cx);
            yard_shell::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_shell::configure_bars(cx, Bars::default());
            cx.set_reduce_motion(true);
            let focus = cx.focus_handle().tab_index(0).tab_stop(true);
            let body_focus = focus.clone();
            let ext = Extension::new(cx, "window_bars_tour").unwrap();
            ext.register(cx, "window_bars_tour.body", &[], move |_, _, _, cx| {
                let focus = body_focus.clone();
                cx.new(|_| PlainBody(focus)).into()
            });
            ext.place_root(cx, "root", "window_bars_tour.body");
            window_bars_tour::init(cx, &ext);
            focus
        });
        let viewport = size(px(1200.), px(900.));
        let window: gpui::WindowHandle<Shell> =
            cx.open_window(viewport, yard_shell::new_shell).unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.activate_window();
            window.set_rem_size(yard_ui::ui_font_size(cx));
            let status_focus = {
                body_focus.focus(window, cx);
                draw_with_shadows(window, cx);
                dispatch_key(window, cx, "f6");
                draw_with_shadows(window, cx);
                window.focused(cx).expect("status bar item focused")
            };
            assert_ne!(
                status_focus, body_focus,
                "FocusNextRegion must move focus onto the status bar item"
            );
            dispatch_key(window, cx, "enter");
            draw_with_shadows(window, cx);
            assert_ne!(
                window.focused(cx).as_ref(),
                Some(&status_focus),
                "activating the tour status item must open and focus its popup"
            );

            let scale = window.scale_factor();
            let background = yard_ui::color("elevated_surface_background", cx).unwrap();
            let border = yard_ui::color("border_variant", cx).unwrap();
            let flat_border = yard_ui::palette(cx).border;
            let quads = quads::reconstruct_quads(&window.painted_quads());
            let frames: Vec<_> = quads
                .iter()
                .filter_map(|surface| {
                    if surface.background != gpui::Background::from(background) {
                        return None;
                    }
                    let edge = quads.iter().find(|quad| {
                        quad.bounds == surface.bounds && quad.border_color == border
                    })?;
                    Some((surface, edge))
                })
                .collect();
            assert_eq!(
                frames.len(),
                1,
                "tour popup must paint exactly one level-two raised frame, got {}",
                frames.len()
            );
            let (surface, edge) = frames[0];
            assert!(
                !quads
                    .iter()
                    .any(|quad| quad.bounds == surface.bounds && quad.border_color == flat_border),
                "tour popup must not draw its own flat border over the shell frame"
            );
            assert_eq!(edge.corner_radii, surface.corner_radii);
            assert_eq!(surface.corner_radii.top_left.as_f32() / scale, 8.);
            for width in [
                edge.border_widths.top,
                edge.border_widths.right,
                edge.border_widths.bottom,
                edge.border_widths.left,
            ] {
                assert_eq!(width.as_f32() / scale, 1.);
            }
            let shadows: Vec<_> = shadows_overlapping(&recorder, surface.bounds)
                .into_iter()
                .map(|shadow| {
                    let offset = (shadow.shape_bounds.origin - surface.bounds.origin)
                        .map(|coordinate| coordinate.as_f32() / scale);
                    assert_eq!(
                        shadow.bounds,
                        shadow.shape_bounds.dilate(shadow.blur_radius * 3.)
                    );
                    assert_eq!(shadow.shape_corner_radii, surface.corner_radii);
                    (
                        offset,
                        shadow.blur_radius.as_f32() / scale,
                        shadow.color,
                        u32::from(shadow.inset.as_bool()),
                    )
                })
                .collect();
            assert_eq!(
                shadows,
                [
                    (point(0., 2.), 3., gpui::hsla(0., 0., 0., 0.12), 0),
                    (point(0., 1.), 0., gpui::hsla(0., 0., 0., 0.06), 0),
                ],
            );
        })
        .unwrap();
    }
}
