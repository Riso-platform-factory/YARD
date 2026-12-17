#[path = "support/contracts.rs"]
mod support;
use gpui::{TestAppContext, px, size};
use support::Fixture;

fn fixture(cx: &mut TestAppContext, width: f32, font: f32) -> Fixture {
    let bytes = serde_json::json!({"language":{"locale":"vi"}, "theme":{"ui_font_size":font}, "sample":{"colours":{"private":"blue"}}}).to_string();
    let mut f = Fixture::with(cx, &bytes, |cx| {
        yard_ui::apply_theme_setting(cx);
        yard_i18n::register(cx, "sample", "vi", r#"{"settings.folders.title":"Danh sách thư mục và cấu hình không gian làm việc rất dài", "settings.colours.title":"Bảng màu sắc dành riêng cho các thư mục của không gian làm việc"}"#).unwrap();
    });
    cx.simulate_window_resize(f.window.into(), size(px(width), px(1000.)));
    f.visual.update(|window, cx| {
        assert_eq!(yard_ui::ui_font_size(cx), px(font));
        window.set_rem_size(yard_ui::ui_font_size(cx));
    });
    f.open();
    f.click("settings-nav:app:sample");
    assert!(f.tree().nodes.iter().any(
        |(_, n)| n.label() == Some("Danh sách thư mục và cấu hình không gian làm việc rất dài")
    ));
    f
}
fn inside(f: &mut Fixture, selector: &'static str) {
    let focus = f.visual.update(|w, cx| {
        settings_editor::debug_control_focus(w, cx, selector).expect("rendered action")
    });
    let mut reached = false;
    for _ in 0..64 {
        if f.visual.update(|w, _| focus.is_focused(w)) {
            reached = true;
            break;
        }
        f.visual.simulate_keystrokes("tab");
        f.draw();
    }
    assert!(reached, "keyboard Tab reaches {selector}");
    let bounds = f.visual.debug_bounds(selector).expect(selector);
    let viewport = f.visual.update(|w, _| w.bounds());
    assert!(bounds.size.width > px(0.) && bounds.size.height > px(0.));
    assert!(
        bounds.left() >= px(0.)
            && bounds.right() <= viewport.size.width
            && bounds.top() >= px(0.)
            && bounds.bottom() <= viewport.size.height,
        "{selector} outside window: {bounds:?}, viewport {viewport:?}"
    );
}
#[gpui::test]
fn narrow_vietnamese_structured_actions_fit_with_default_and_larger_font(cx: &mut TestAppContext) {
    for font in [16., 24.] {
        let mut app = cx.new_app();
        let mut f = fixture(&mut app, 560., font);
        for selector in [
            "move-up:sample.folders:0",
            "move-down:sample.folders:0",
            "remove:sample.folders:0",
            "move-up:sample.folders:1",
            "move-down:sample.folders:1",
            "remove:sample.folders:1",
            "add:sample.folders",
            "remove:sample.colours:private",
            "add:sample.colours",
        ] {
            inside(&mut f, selector);
        }
        f.focus("add:sample.colours");
        f.visual.simulate_keystrokes("enter");
        f.draw();
        inside(&mut f, "confirm-add:sample.colours");
    }
}
#[gpui::test]
fn wide_form_field_groups_stay_within_the_form_maximum(cx: &mut TestAppContext) {
    let mut f = fixture(cx, 2200., 16.);
    let maximum = f
        .visual
        .update(|_, cx| (yard_ui::Space::S48.rems(cx) * 16.).to_pixels(yard_ui::ui_font_size(cx)));
    let scale = f
        .visual
        .update(|window, _| f64::from(window.scale_factor()));
    let tree = f.tree();
    let groups: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| {
            n.role() == gpui::Role::Group
                && ["Folders", "Colours", "Greeting"].contains(&n.label().unwrap_or_default())
        })
        .collect();
    assert!(!groups.is_empty());
    for (_, group) in groups {
        let bounds = group.bounds().expect("production layout bounds");
        assert!(
            (bounds.x1 - bounds.x0) / scale <= f64::from(f32::from(maximum)) + 1.,
            "unbounded form: {bounds:?}, maximum {maximum:?}"
        );
    }
}
