use gpui::{App, AppContext, IntoElement, ParentElement, Render, TestAppContext, div, rgb};
use yard_shell::Extension;
use yard_test::TestApp;
use yard_ui::{Color, ColorDefinition, Divider, DividerColor, color};

fn first(cx: &mut App, ext: &Extension) {
    ext.register_colors(
        cx,
        &[
            ColorDefinition::new("badge_2-x", "Badge color")
                .light(rgb(0x102030))
                .dark(rgb(0x405060))
                .high_contrast_light(rgb(0x708090))
                .high_contrast_dark(rgb(0xa0b0c0)),
            ColorDefinition::new("fallback", "Normal defaults in high contrast")
                .light(rgb(0x123456))
                .dark(rgb(0x654321)),
            ColorDefinition::new("forward", "Forward reference")
                .light(Color::Token("second.target"))
                .dark(Color::Token("second.target")),
            ColorDefinition::new("builtin_ref", "Border reference")
                .light(Color::Token("border"))
                .dark(Color::Token("border")),
            ColorDefinition::new("missing", "Missing reference")
                .light(rgb(0x234567))
                .dark(Color::Token("second.missing")),
            ColorDefinition::new("cycle_a", "First cycle member")
                .light(rgb(0x345678))
                .dark(Color::Token("first.cycle_b")),
            ColorDefinition::new("cycle_b", "Second cycle member")
                .light(Color::Token("first.cycle_a"))
                .dark(Color::Token("first.cycle_a")),
            ColorDefinition::new("self_ref", "Self-reference")
                .light(rgb(0x456789))
                .dark(Color::Token("first.self_ref")),
            ColorDefinition::new("duplicate", "Original")
                .light(rgb(0x111111))
                .dark(rgb(0x222222)),
            ColorDefinition::new("duplicate", "Duplicate")
                .light(rgb(0x333333))
                .dark(rgb(0x444444)),
            ColorDefinition::new("Bad", "Invalid uppercase")
                .light(rgb(0xffffff))
                .dark(rgb(0xffffff)),
            ColorDefinition::new("1bad", "Invalid initial digit")
                .light(rgb(0xffffff))
                .dark(rgb(0xffffff)),
            ColorDefinition::new("second.target", "Foreign ID")
                .light(rgb(0xffffff))
                .dark(rgb(0xffffff)),
        ],
    );
    ext.register(cx, "first.divider", &[], |_, _, _, cx| {
        cx.new(|_| BorderDivider).into()
    });
    ext.place_root(cx, "root", "first.divider");
}

fn second(cx: &mut App, ext: &Extension) {
    ext.register_colors(
        cx,
        &[ColorDefinition::new("target", "Reference target")
            .light(rgb(0x214365))
            .dark(rgb(0x563412))],
    );
}

struct BorderDivider;

impl Render for BorderDivider {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().child(Divider::horizontal().color(DividerColor::Border))
    }
}

fn boot(cx: &mut TestAppContext, settings: &str) -> TestApp {
    TestApp::builder()
        .extension("first", first)
        .extension("second", second)
        .settings(settings.parse().expect("valid settings JSON"))
        .boot(cx)
}

fn expect_color(cx: &App, id: &str, expected: u32) {
    assert_eq!(color(id, cx), Some(rgb(expected).into()), "{id}");
}

#[gpui::test]
fn defaults_and_references_follow_effective_appearance(cx: &mut TestAppContext) {
    let app = boot(cx, r#"{"theme":{"mode":"dark"}}"#);
    cx.read(|cx| {
        expect_color(cx, "first.badge_2-x", 0x405060);
        expect_color(cx, "first.fallback", 0x654321);
        expect_color(cx, "first.forward", 0x563412);
        assert_eq!(
            color("first.builtin_ref", cx),
            Some(yard_ui::palette(cx).border)
        );
        for id in [
            "missing",
            "cycle_a",
            "cycle_b",
            "self_ref",
            "duplicate",
            "Bad",
            "1bad",
            "second.target",
        ] {
            assert_eq!(color(&format!("first.{id}"), cx), None, "{id}");
        }
        assert_eq!(color("badge_2-x", cx), None);
    });
    cx.update(|cx| yard_ui::set_high_contrast(cx, true));
    cx.read(|cx| {
        expect_color(cx, "first.badge_2-x", 0xa0b0c0);
        expect_color(cx, "first.fallback", 0x654321);
    });
    app.write_settings(cx, r#"{"theme":{"mode":"light"}}"#.parse().unwrap());
    cx.read(|cx| {
        expect_color(cx, "first.badge_2-x", 0x708090);
        expect_color(cx, "first.fallback", 0x123456);
        expect_color(cx, "first.forward", 0x214365);
        expect_color(cx, "first.missing", 0x234567);
        expect_color(cx, "first.cycle_a", 0x345678);
        expect_color(cx, "first.cycle_b", 0x345678);
        expect_color(cx, "first.self_ref", 0x456789);
    });
    cx.update(|cx| yard_ui::set_high_contrast(cx, false));
    cx.read(|cx| expect_color(cx, "first.badge_2-x", 0x102030));
}

#[gpui::test]
fn preloaded_overrides_apply_to_tokens_and_component_paint_and_reload_live(
    cx: &mut TestAppContext,
) {
    let app = boot(
        cx,
        r##"{"theme":{"mode":"dark","color_customizations":{
        "border":"#a3d", "second.target":"#112233", "[One Dark]":{"second.target":"#445566"},
        "[one dark]":{"second.target":"#abcdef"}
    }}}"##,
    );
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Dark");
        assert_eq!(yard_ui::palette(cx).border, gpui::Hsla::from(rgb(0xaa33dd)));
        expect_color(cx, "border", 0xaa33dd);
        expect_color(cx, "first.builtin_ref", 0xaa33dd);
        expect_color(cx, "second.target", 0x445566);
        expect_color(cx, "first.forward", 0x445566);
    });
    app.visual(cx).update(|window, _| {
        assert!(
            window
                .painted_quads()
                .iter()
                .any(|quad| quad.background
                    == gpui::Background::from(gpui::Hsla::from(rgb(0xaa33dd)))),
            "the divider paints the overridden border"
        );
    });

    let settings = |mode: &str| {
        format!(
            r##"{{"theme":{{"mode":"{mode}","color_customizations":{{
        "second.target":"#112233","[One Dark]":{{"second.target":"#778899", "border":"#12345680"}}
    }}}}}}"##
        )
        .parse()
        .unwrap()
    };
    app.write_settings(cx, settings("dark"));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Dark");
        expect_color(cx, "first.forward", 0x778899);
        assert_eq!(color("border", cx), Some(gpui::rgba(0x12345680).into()));
    });
    app.write_settings(cx, settings("light"));
    cx.read(|cx| {
        assert_eq!(yard_ui::active_theme(cx), "One Light");
        expect_color(cx, "first.forward", 0x112233);
    });
    app.write_settings(cx, settings("dark"));
    cx.read(|cx| expect_color(cx, "first.forward", 0x778899));

    app.write_settings(cx, r#"{"theme":{"mode":"dark"}}"#.parse().unwrap());
    cx.read(|cx| {
        expect_color(cx, "first.forward", 0x563412);
        assert_ne!(color("border", cx), Some(gpui::rgba(0x12345680).into()));
        assert_ne!(color("border", cx), Some(rgb(0xaa33dd).into()));
        assert_eq!(color("border", cx), Some(yard_ui::palette(cx).border));
    });
}

fn register_owner(cx: &mut App, ext: &Extension) {
    ext.register_colors(
        cx,
        &[ColorDefinition::new("badge", "Owned color")
            .light(rgb(0x123456))
            .dark(rgb(0x654321))],
    );
}

#[gpui::test]
fn extension_handle_rejects_foreign_and_reserved_ids(cx: &mut TestAppContext) {
    TestApp::builder()
        .extension("owner", register_owner)
        .extension("other", |cx, ext| {
            for name in ["owner.badge", "owner.missing", "yard.badge", "border"] {
                ext.register_colors(
                    cx,
                    &[ColorDefinition::new(name, "Other extension's contribution")
                        .light(rgb(0xabcdef))
                        .dark(rgb(0xabcdef))],
                );
            }
        })
        .settings(r#"{"theme":{"mode":"dark"}}"#.parse().unwrap())
        .boot(cx);

    cx.read(|cx| {
        expect_color(cx, "owner.badge", 0x654321);
        assert_eq!(color("owner.missing", cx), None);
        assert_eq!(color("yard.badge", cx), None);
        assert_eq!(color("other.owner.badge", cx), None);
        assert_eq!(color("other.yard.badge", cx), None);
        assert_eq!(color("border", cx), Some(yard_ui::palette(cx).border));
        assert_ne!(color("border", cx), Some(rgb(0xabcdef).into()));
        expect_color(cx, "other.border", 0xabcdef);
    });
}

#[gpui::test]
fn public_ui_registration_cannot_impersonate_an_extension(cx: &mut TestAppContext) {
    TestApp::builder()
        .extension("owner", register_owner)
        .extension("other", |cx, _| {
            let claimed = yard_ui::claim_color_namespace(cx, "owner").map(|owner| {
                yard_ui::register_colors(
                    cx,
                    &owner,
                    &[
                        ColorDefinition::new("badge", "Duplicate owned color")
                            .light(rgb(0xabcdef))
                            .dark(rgb(0xabcdef)),
                        ColorDefinition::new("missing", "Forged owned color")
                            .light(rgb(0xabcdef))
                            .dark(rgb(0xabcdef)),
                    ],
                );
            });
            assert!(claimed.is_none(), "a foreign namespace cannot be claimed");
        })
        .settings(r#"{"theme":{"mode":"dark"}}"#.parse().unwrap())
        .boot(cx);

    cx.read(|cx| {
        assert_eq!(
            (color("owner.badge", cx), color("owner.missing", cx)),
            (Some(rgb(0x654321).into()), None),
            "another extension cannot invalidate or create the owner's tokens"
        );
    });
}

#[gpui::test]
fn startup_claims_later_and_disabled_color_namespaces_before_init(cx: &mut TestAppContext) {
    TestApp::builder()
        .extension("first", |cx, _| {
            for name in ["later", "disabled", "yard", "yard.badge"] {
                assert!(
                    yard_ui::claim_color_namespace(cx, name).is_none(),
                    "{name} is already owned or reserved"
                );
            }
        })
        .extension("later", register_owner)
        .extension("disabled", |_, _| panic!("disabled extension initialized"))
        .settings(
            r#"{"theme":{"mode":"dark"},"extensions":{"disabled":false}}"#
                .parse()
                .unwrap(),
        )
        .boot(cx);

    cx.read(|cx| expect_color(cx, "later.badge", 0x654321));
}

#[gpui::test]
fn late_color_claim_is_refused_without_blocking_an_extension_handle(cx: &mut TestAppContext) {
    TestApp::builder()
        .extension("probe", |cx, _| {
            assert!(yard_ui::claim_color_namespace(cx, "during_init").is_none());
        })
        .boot(cx);

    cx.update(|cx| {
        assert!(yard_ui::claim_color_namespace(cx, "late").is_none());
        let extension = Extension::new(cx, "late").expect("late shell handle remains available");
        register_owner(cx, &extension);
    });
    cx.read(|cx| assert_eq!(color("late.badge", cx), None));
}
