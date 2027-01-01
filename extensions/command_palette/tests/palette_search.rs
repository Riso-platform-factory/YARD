#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
#[path = "../../../crates/yard_ui/tests/support/focus_frame.rs"]
#[allow(dead_code)]
mod focus_frame;

use gpui::{Role, TestAppContext, px};
use yard_test::TestApp;

gpui::actions!(tour_list, [OpenGlobalShortcutsTour]);

#[cfg(target_os = "macos")]
const OPEN: &str = "cmd-shift-p";
#[cfg(not(target_os = "macos"))]
const OPEN: &str = "ctrl-shift-p";

#[gpui::test]
fn contiguous_word_start_ranks_before_scattered_action_name_letters(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("tour_list", |cx, ext| {
            ext.register_strings(
                cx,
                "en",
                r#"{"action.open_global_shortcuts_tour":"Tours: Open Global shortcuts"}"#,
            )
            .unwrap();
            ext.on_action::<OpenGlobalShortcutsTour>(cx, |_, _, _| {});
        })
        .boot(cx);
    let mut visual = app.visual(cx);
    visual.simulate_keystrokes(OPEN);
    app.draw(cx);
    visual.simulate_input("light");
    app.draw(cx);
    let tree = a11y::draw_tree(&mut visual);
    let (list, _) = a11y::find_by_role(&tree, Role::ListBox);
    let labels: Vec<_> = a11y::descendants(&tree, list)
        .into_iter()
        .filter(|(_, node)| node.role() == Role::ListBoxOption)
        .map(|(_, node)| node.label().unwrap())
        .collect();
    assert!(
        labels.contains(&"Tours: Open Global shortcuts"),
        "{labels:?}"
    );
    assert!(
        labels.contains(&"Switch Between Light and Dark Theme"),
        "{labels:?}"
    );
    assert_eq!(
        labels.first().copied(),
        Some("Switch Between Light and Dark Theme"),
        "light should select the contiguous word before scattered letters: {labels:?}"
    );
}

fn check_query_inset(cx: &mut TestAppContext, density: &str) {
    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .settings(
            format!(r#"{{"theme":{{"ui_density":"{density}","ui_font_size":16}}}}"#)
                .parse()
                .unwrap(),
        )
        .boot(cx);
    let mut visual = app.visual(cx);
    visual.simulate_keystrokes(OPEN);
    app.draw(cx);
    visual.simulate_input("light");
    #[cfg(target_os = "macos")]
    visual.simulate_keystrokes("cmd-left");
    #[cfg(not(target_os = "macos"))]
    visual.simulate_keystrokes("home");
    app.draw(cx);
    let tree = a11y::draw_tree(&mut visual);
    let (_, input) = a11y::find_by_role(&tree, Role::TextInput);
    assert_eq!(input.value(), Some("light"));
    let viewport = visual
        .update(|window, _| gpui::Bounds::new(gpui::point(px(0.), px(0.)), window.viewport_size()));
    let rings = focus_frame::focused_borders(&mut visual, viewport);
    assert_eq!(rings.len(), 1, "{density}: one query focus ring: {rings:?}");
    let ring = rings[0];
    let (horizontal, vertical) = visual.update(|window, cx| {
        (
            yard_ui::Space::S8.px(window, cx),
            yard_ui::Space::S4.px(window, cx),
        )
    });
    let caret = visual.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .iter()
            .find_map(|quad| {
                let bounds = quad.bounds.map(|v| px(v.as_f32() / scale));
                (bounds.size.width <= px(2.)
                    && bounds.size.height > px(8.)
                    && ring.dilate(px(0.5)).contains(&bounds.origin)
                    && ring.dilate(px(0.5)).contains(&bounds.bottom_right())
                    && quad.background.as_solid().is_some_and(|color| color.a > 0.)
                    && quad.border_widths == Default::default())
                .then_some(bounds)
            })
            .unwrap_or_else(|| panic!("the query paints its caret at the start of the text: ring={ring:?}, narrow quads={:?}", window.painted_quads().iter().filter(|q| q.bounds.size.width.as_f32() / scale <= 3.).collect::<Vec<_>>()))
    });
    assert!(
        (caret.left() - ring.left() - horizontal - px(1.)).abs() <= px(0.5)
            && caret.top() - ring.top() >= vertical
            && ring.bottom() - caret.bottom() >= vertical,
        "{density}: query text needs the field inset ({horizontal:?} horizontal, {vertical:?} vertical) inside its ring: ring={ring:?}, text origin={caret:?}"
    );
}

#[gpui::test]
fn compact_query_text_is_inset_inside_its_ring(cx: &mut TestAppContext) {
    check_query_inset(cx, "compact");
}

#[gpui::test]
fn default_query_text_is_inset_inside_its_ring(cx: &mut TestAppContext) {
    check_query_inset(cx, "default");
}

#[gpui::test]
fn comfortable_query_text_is_inset_inside_its_ring(cx: &mut TestAppContext) {
    check_query_inset(cx, "comfortable");
}
