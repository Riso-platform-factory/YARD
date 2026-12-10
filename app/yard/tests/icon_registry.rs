#[path = "fixtures/icon_registry/mod.rs"]
mod fixtures;

use fixtures::{INVALID, ORIGINAL, OTHER, OVERSIZED, REPLACEMENT, mount};
use gpui::{
    AppContext, AssetSource, Context, IntoElement, ParentElement, Render, Styled, TestAppContext,
    Window, WindowButton, WindowControls, div, px, size,
};
use serde_json::json;
use yard_shell::Extension;
use yard_test::TestApp;
use yard_ui::{
    Assets, Button, Dropdown, Icon, IconButton, IconDraw, IconId, IconName, IconSize, Modal,
    ModalHeader, ProductIconTheme, Tab, TextColor, Toast, ToastKind, ToastLayer, WindowButtons,
    WindowsWindowButtons, clear_icon_draws_for_test, icon_draws_for_test, icon_id,
};

fn builtin_bytes(icon: IconName) -> std::borrow::Cow<'static, [u8]> {
    Assets.load(icon.path()).unwrap().unwrap()
}

fn draw(app: &TestApp, cx: &mut TestAppContext, id: &str) -> IconDraw {
    cx.update(clear_icon_draws_for_test);
    app.draw(cx);
    cx.read(|cx| {
        icon_draws_for_test(cx)
            .into_iter()
            .find(|draw| draw.id.as_str() == id)
            .unwrap_or_else(|| panic!("expected {id} to draw"))
    })
}

#[gpui::test]
fn ids_find_every_builtin_and_only_successful_registrations(cx: &mut TestAppContext) {
    TestApp::builder()
        .extension("sample", |cx, ext| {
            let id = ext.register_icon(cx, "badge_2-x", ORIGINAL).unwrap();
            assert_eq!(id.as_str(), "sample.badge_2-x");
            for (name, bytes) in [
                ("0bad", ORIGINAL),
                ("empty", &[][..]),
                ("oversized", &OVERSIZED[..]),
                ("malformed", INVALID),
            ] {
                assert!(ext.register_icon(cx, name, bytes).is_err(), "{name}");
                assert!(icon_id(cx, &format!("sample.{name}")).is_none());
            }
            assert!(ext.register_icon(cx, "badge_2-x", REPLACEMENT).is_err());
        })
        .boot(cx);

    cx.read(|cx| {
        for &name in IconName::ALL {
            let stem = name
                .path()
                .strip_prefix("icons/")
                .unwrap()
                .strip_suffix(".svg")
                .unwrap();
            let expected = format!("yard.{stem}");
            assert_eq!(IconId::from(name).as_str(), expected);
            assert_eq!(icon_id(cx, &expected).unwrap().as_str(), expected);
        }
        assert_eq!(
            icon_id(cx, "sample.badge_2-x").unwrap().as_str(),
            "sample.badge_2-x"
        );
        for missing in [
            "sample.missing",
            "yard.clsoe",
            "badge_2-x",
            "sample.malformed",
        ] {
            assert!(icon_id(cx, missing).is_none(), "{missing}");
        }
    });
}

struct SavedExtension(Extension);
impl gpui::Global for SavedExtension {}

#[gpui::test]
fn ownership_init_and_enablement_gate_icon_registration(cx: &mut TestAppContext) {
    TestApp::builder()
        .extension("intruder", |cx, ext| {
            for name in [
                "owner.badge",
                "owner.injected",
                "yard.close",
                "yard.injected",
            ] {
                assert!(ext.register_icon(cx, name, OTHER).is_err(), "{name}");
            }
            for namespace in ["owner", "yard", "disabled"] {
                assert!(
                    yard_ui::claim_color_namespace(cx, namespace).is_none(),
                    "{namespace} must already be owned or reserved"
                );
            }
            assert!(Extension::new(cx, "owner").is_none());
        })
        .extension("owner", |cx, ext| {
            ext.register_icon(cx, "badge", ORIGINAL).unwrap();
            cx.set_global(SavedExtension(ext.clone()));
        })
        .extension("later", |cx, _| {
            let owner = cx.global::<SavedExtension>().0.clone();
            assert!(owner.register_icon(cx, "after-owner-init", OTHER).is_err());
        })
        .extension("yard", |cx, ext| {
            assert!(ext.register_icon(cx, "injected", OTHER).is_err());
        })
        .extension("disabled", |cx, ext| {
            let _ = ext.register_icon(cx, "badge", ORIGINAL);
            panic!("disabled extension initialized");
        })
        .settings(json!({"extensions": {"disabled": false}}))
        .boot(cx);

    cx.update(|cx| {
        let ext = cx.global::<SavedExtension>().0.clone();
        assert!(ext.register_icon(cx, "late", ORIGINAL).is_err());
        assert!(icon_id(cx, "owner.badge").is_some());
        for missing in [
            "owner.injected",
            "owner.late",
            "owner.after-owner-init",
            "yard.injected",
            "disabled.badge",
            "intruder.owner.badge",
            "intruder.owner.injected",
            "intruder.yard.close",
            "intruder.yard.injected",
        ] {
            assert!(icon_id(cx, missing).is_none(), "{missing}");
        }
    });
}

#[gpui::test]
fn registered_icon_uses_first_bytes_requested_size_and_live_semantic_color(
    cx: &mut TestAppContext,
) {
    let app = TestApp::builder()
        .extension("sample", |cx, ext| {
            ext.register_icon(cx, "badge", ORIGINAL).unwrap();
            assert!(ext.register_icon(cx, "badge", REPLACEMENT).is_err());
        })
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);

    mount(&app, cx, |_, cx| {
        div()
            .child(
                Icon::new(icon_id(cx, "sample.badge").unwrap())
                    .size(IconSize::Small)
                    .color(TextColor::Muted),
            )
            .child(IconButton::new("close", IconName::Close))
            .into_any_element()
    });
    let dark = draw(&app, cx, "sample.badge");
    let expected_size = app
        .visual(cx)
        .update(|window, _| IconSize::Small.rems().to_pixels(window.rem_size()));
    assert_eq!(dark.bytes, ORIGINAL);
    assert_eq!(dark.size, expected_size);
    assert_eq!(dark.color, cx.read(|cx| TextColor::Muted.hsla(cx)));
    assert_eq!(
        draw(&app, cx, "yard.close").bytes,
        builtin_bytes(IconName::Close).as_ref()
    );

    app.write_settings(cx, json!({"theme": {"mode": "light"}}));
    let light = draw(&app, cx, "sample.badge");
    assert_eq!(light.bytes, ORIGINAL);
    assert_eq!(light.size, dark.size);
    assert_eq!(light.color, cx.read(|cx| TextColor::Muted.hsla(cx)));
    assert_ne!(light.color, dark.color);
}

struct SecondWindow;

impl Render for SecondWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Icon::new(IconName::Close).size(IconSize::XLarge)
    }
}

#[gpui::test]
fn settings_switch_and_restore_shapes_without_changing_size_or_tint(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("theme-maker", |cx, ext| {
            ext.register_product_icon_theme(
                cx,
                ProductIconTheme::new("Outline")
                    .icon("yard.close", REPLACEMENT)
                    .icon("sample.badge", OTHER)
                    .icon("yard.plus", INVALID)
                    .icon("missing.badge", OTHER),
            );
            ext.register_product_icon_theme(
                cx,
                ProductIconTheme::new("Default").icon("yard.close", OTHER),
            );
        })
        .extension("sample", |cx, ext| {
            ext.register_icon(cx, "badge", ORIGINAL).unwrap();
            ext.register_product_icon_theme(
                cx,
                ProductIconTheme::new("Outline").icon("yard.close", OTHER),
            );
        })
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);

    mount(&app, cx, |_, cx| {
        div()
            .child(
                Icon::new(IconName::Close)
                    .size(IconSize::Small)
                    .color(TextColor::Muted),
            )
            .child(
                IconButton::new("badge", icon_id(cx, "sample.badge").unwrap())
                    .icon_size(IconSize::XLarge)
                    .icon_color(TextColor::Accent),
            )
            .child(Icon::new(IconName::Plus))
            .child(Icon::new(IconName::Check))
            .into_any_element()
    });

    let cases = [
        (
            "yard.close",
            builtin_bytes(IconName::Close),
            Some(REPLACEMENT),
        ),
        ("sample.badge", ORIGINAL.into(), Some(OTHER)),
        ("yard.plus", builtin_bytes(IconName::Plus), None),
        ("yard.check", builtin_bytes(IconName::Check), None),
    ];
    let initial = cases.each_ref().map(|(id, original, _)| {
        let value = draw(&app, cx, id);
        assert_eq!(value.bytes, original.as_ref(), "{id}");
        value
    });
    cx.update(clear_icon_draws_for_test);
    let _second = cx.open_window(size(px(320.), px(240.)), |_, _| SecondWindow);
    cx.run_until_parked();
    let second_close = cx.read(|cx| {
        icon_draws_for_test(cx)
            .into_iter()
            .find(|value| value.id.as_str() == "yard.close" && value.size != initial[0].size)
            .expect("the second window drew its larger close icon")
    });
    assert_eq!(second_close.bytes, builtin_bytes(IconName::Close).as_ref());

    for (name, themed) in [
        ("Outline", true),
        ("Missing Theme", false),
        ("Outline", true),
        ("Default", false),
    ] {
        cx.update(clear_icon_draws_for_test);
        app.write_settings(
            cx,
            json!({"theme": {"mode": "dark", "product_icon_theme": name}}),
        );
        // GPUI's test mode draws invalidated windows when it flushes effects.
        // Forcing a frame here would hide a missing window refresh.
        let draws = cx.read(icon_draws_for_test);
        for ((id, original, replacement), baseline) in cases.iter().zip(&initial) {
            let value = draws
                .iter()
                .find(|value| value.id.as_str() == *id && value.size == baseline.size)
                .unwrap_or_else(|| panic!("{name} did not redraw {id} in the first window"));
            let expected = if themed {
                replacement.as_deref().unwrap_or(original.as_ref())
            } else {
                original.as_ref()
            };
            assert_eq!(value.bytes, expected, "{name}: {id}");
            assert_eq!(value.size, baseline.size, "{name}: {id}");
            assert_eq!(value.color, baseline.color, "{name}: {id}");
        }
        let value = draws
            .iter()
            .find(|value| value.id.as_str() == "yard.close" && value.size == second_close.size)
            .unwrap_or_else(|| panic!("{name} did not redraw the second window"));
        assert_eq!(
            value.bytes,
            if themed {
                REPLACEMENT
            } else {
                second_close.bytes
            },
            "{name}: second window"
        );
        assert_eq!(value.color, second_close.color, "{name}: second window");
    }
    cx.read(|cx| assert!(icon_id(cx, "missing.badge").is_none()));
}

#[gpui::test]
fn each_icon_consumer_draws_its_product_theme_override(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("theme-maker", |cx, ext| {
            ext.register_icon(cx, "start", ORIGINAL).unwrap();
            ext.register_icon(cx, "end", OTHER).unwrap();
            let mut theme = ProductIconTheme::new("Shapes")
                .icon("theme-maker.start", REPLACEMENT)
                .icon("theme-maker.end", REPLACEMENT);
            for id in [
                "yard.close",
                "yard.chevron_down",
                "yard.info",
                "yard.generic_close",
                "yard.generic_maximize",
                "yard.generic_minimize",
                "yard.generic_restore",
            ] {
                theme = theme.icon(id, REPLACEMENT);
            }
            ext.register_product_icon_theme(cx, theme);
        })
        .settings(json!({"theme": {"product_icon_theme": "Shapes"}}))
        .boot(cx);

    mount(&app, cx, |_, _| {
        Icon::new(IconName::Close).into_any_element()
    });
    assert_eq!(draw(&app, cx, "yard.close").bytes, REPLACEMENT, "Icon");

    mount(&app, cx, |_, _| {
        IconButton::new("close", IconName::Close).into_any_element()
    });
    assert_eq!(
        draw(&app, cx, "yard.close").bytes,
        REPLACEMENT,
        "IconButton"
    );
    mount(&app, cx, |_, cx| {
        Button::new("button", "Button")
            .start_icon(icon_id(cx, "theme-maker.start").unwrap())
            .end_icon(icon_id(cx, "theme-maker.end").unwrap())
            .into_any_element()
    });
    assert_eq!(
        draw(&app, cx, "theme-maker.start").bytes,
        REPLACEMENT,
        "Button start"
    );
    assert_eq!(
        draw(&app, cx, "theme-maker.end").bytes,
        REPLACEMENT,
        "Button end"
    );

    mount(&app, cx, |_, cx| {
        div()
            .child(
                Tab::new("closable", "Tab")
                    .icon(icon_id(cx, "theme-maker.start").unwrap())
                    .on_close(|_, _| {}),
            )
            .into_any_element()
    });
    app.draw(cx);
    let mut visual = app.visual(cx);
    let tab = visual.debug_bounds("TAB-closable").expect("tab bounds");
    visual.simulate_mouse_move(tab.center(), None, Default::default());
    assert_eq!(draw(&app, cx, "yard.close").bytes, REPLACEMENT, "tab close");
    assert_eq!(
        draw(&app, cx, "theme-maker.start").bytes,
        REPLACEMENT,
        "tab leading icon"
    );

    mount(&app, cx, |_, _| {
        Dropdown::new("choice", "Choose", vec!["One".into()], Some(0)).into_any_element()
    });
    assert_eq!(
        draw(&app, cx, "yard.chevron_down").bytes,
        REPLACEMENT,
        "dropdown chevron"
    );

    mount(&app, cx, |_, _| {
        Modal::new("modal")
            .header(ModalHeader::new().headline("Modal").on_dismiss(|_, _| {}))
            .into_any_element()
    });
    assert_eq!(
        draw(&app, cx, "yard.close").bytes,
        REPLACEMENT,
        "modal close"
    );

    let toast = cx.update(|cx| {
        cx.new(|cx| {
            let mut layer = ToastLayer::new();
            layer.show_toast(Toast::new(ToastKind::Info, "Saved"), cx);
            layer
        })
    });
    mount(&app, cx, move |_, _| {
        div().size_full().child(toast.clone()).into_any_element()
    });
    assert_eq!(draw(&app, cx, "yard.info").bytes, REPLACEMENT, "toast icon");
    assert_eq!(
        draw(&app, cx, "yard.close").bytes,
        REPLACEMENT,
        "toast dismiss"
    );

    for (maximized, middle) in [
        (false, "yard.generic_maximize"),
        (true, "yard.generic_restore"),
    ] {
        mount(&app, cx, move |_, _| {
            let mut buttons = [None; gpui::MAX_BUTTONS_PER_SIDE];
            buttons[..3].copy_from_slice(&[
                Some(WindowButton::Minimize),
                Some(WindowButton::Maximize),
                Some(WindowButton::Close),
            ]);
            WindowButtons::new("controls", buttons)
                .maximized(maximized)
                .supported(WindowControls {
                    minimize: true,
                    maximize: true,
                    ..Default::default()
                })
                .into_any_element()
        });
        for id in ["yard.generic_minimize", middle, "yard.generic_close"] {
            assert_eq!(
                draw(&app, cx, id).bytes,
                REPLACEMENT,
                "window controls: {id}"
            );
        }
        mount(&app, cx, move |_, _| {
            div()
                .h_10()
                .child(
                    WindowsWindowButtons::new("windows-controls")
                        .preview()
                        .maximized(maximized),
                )
                .into_any_element()
        });
        for id in ["yard.generic_minimize", middle, "yard.generic_close"] {
            assert_eq!(
                draw(&app, cx, id).bytes,
                REPLACEMENT,
                "Windows caption controls: {id}"
            );
        }
    }
}

const UNSAFE_SVGS: [(&str, IconName, &[u8]); 6] = [
    ("local-image", IconName::Close, concat!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1 1h2v2z"/><image width="16" height="16" href=""#,
        env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/icon_registry/local-image.svg",
        r#""/></svg>"#,
    ).as_bytes()),
    ("data-image", IconName::Plus, br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1 1h2v2z"/><image width="1" height="1" href="data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw=="/></svg>"#),
    ("outside-href", IconName::Check, br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1 1h2v2z"/><use href="local-image.svg#shape"/></svg>"#),
    ("outside-xlink", IconName::Info, br#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 16 16"><path d="M1 1h2v2z"/><use xlink:href="local-image.svg#shape"/></svg>"#),
    ("filter-fragment", IconName::ChevronDown, br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><defs><filter id="sample"><feImage href="#missing"/></filter></defs><path d="M1 1h8v8z" filter="url(#sample)"/></svg>"##),
    ("filter-file", IconName::ChevronRight, concat!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><defs><filter id="sample"><feImage href=""#,
        env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/icon_registry/local-image.svg",
        r#""/></filter></defs><path d="M1 1h8v8z" filter="url(#sample)"/></svg>"#,
    ).as_bytes()),
];
const INTERNAL_USE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><defs><path id="shape" d="M1 1h8v8z"/></defs><use href="#shape"/></svg>"##;

#[gpui::test]
fn svg_registration_allows_internal_references_and_refuses_external_resources(
    cx: &mut TestAppContext,
) {
    assert!(
        std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/icon_registry/local-image.svg"
        ))
        .is_file()
    );
    TestApp::builder()
        .extension("validation", |cx, ext| {
            assert!(ext.register_icon(cx, "internal", INTERNAL_USE).is_ok());
            let accepted: Vec<_> = UNSAFE_SVGS
                .iter()
                .filter(|(name, _, svg)| {
                    let result = ext.register_icon(cx, name, svg);
                    result.is_ok() || icon_id(cx, &format!("validation.{name}")).is_some()
                })
                .map(|(name, _, _)| name)
                .collect();
            assert!(
                accepted.is_empty(),
                "published forbidden SVGs: {accepted:?}"
            );
        })
        .boot(cx);
}

#[gpui::test]
fn product_theme_drops_external_resources_but_keeps_internal_references(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("validation", |cx, ext| {
            let mut theme = ProductIconTheme::new("Validation").icon("yard.warning", INTERNAL_USE);
            for (_, icon, svg) in UNSAFE_SVGS {
                theme = theme.icon(IconId::from(icon).as_str(), svg);
            }
            ext.register_product_icon_theme(cx, theme);
        })
        .settings(json!({"theme": {"product_icon_theme": "Validation"}}))
        .boot(cx);
    mount(&app, cx, |_, _| {
        div()
            .children(UNSAFE_SVGS.map(|(_, icon, _)| Icon::new(icon)))
            .child(Icon::new(IconName::Warning))
            .into_any_element()
    });
    assert_eq!(draw(&app, cx, "yard.warning").bytes, INTERNAL_USE);
    let replaced: Vec<_> = UNSAFE_SVGS
        .into_iter()
        .filter_map(|(name, icon, _)| {
            let id = IconId::from(icon);
            (draw(&app, cx, id.as_str()).bytes != builtin_bytes(icon).as_ref()).then_some(name)
        })
        .collect();
    assert!(
        replaced.is_empty(),
        "forbidden SVGs replaced defaults: {replaced:?}"
    );
}

#[gpui::test]
fn windows_caption_replaces_only_themed_buttons(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("partial", |cx, ext| {
            ext.register_product_icon_theme(
                cx,
                ProductIconTheme::new("Partial").icon("yard.generic_close", REPLACEMENT),
            )
        })
        .settings(json!({"theme": {"product_icon_theme": "Partial"}}))
        .boot(cx);
    mount(&app, cx, |_, _| {
        div()
            .h_10()
            .child(
                WindowsWindowButtons::new("windows-controls")
                    .preview()
                    .maximized(false),
            )
            .into_any_element()
    });
    assert_eq!(draw(&app, cx, "yard.generic_close").bytes, REPLACEMENT);

    // The headless window exposes icon draws, but not the caption glyph text.
    cx.read(|cx| {
        let draws = icon_draws_for_test(cx);
        for id in ["yard.generic_minimize", "yard.generic_maximize"] {
            assert!(
                !draws.iter().any(|draw| draw.id.as_str() == id),
                "{id} must use a glyph"
            );
        }
    });
}

#[gpui::test]
fn product_icon_theme_replaces_lucide_icon_and_restores_default(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("lucide-theme", |cx, ext| {
            ext.register_product_icon_theme(
                cx,
                ProductIconTheme::new("Lucide Override").icon("yard.calendar", REPLACEMENT),
            );
        })
        .settings(json!({"theme": {"mode": "dark"}}))
        .boot(cx);

    let calendar = cx
        .read(|cx| icon_id(cx, "yard.calendar"))
        .expect("Lucide icon yard.calendar must resolve through icon_id");
    assert_eq!(calendar.as_str(), "yard.calendar");

    let disk_calendar = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("repository root")
            .join("crates/yard_ui/assets/lucide/calendar.svg"),
    )
    .expect("crates/yard_ui/assets/lucide/calendar.svg exists");
    let bundled_calendar = Assets
        .load("icons/calendar.svg")
        .unwrap()
        .expect("icons/calendar.svg must be bundled in Assets");
    assert_eq!(bundled_calendar.as_ref(), disk_calendar.as_slice());

    let calendar_for_mount = calendar.clone();
    mount(&app, cx, move |_, _| {
        div()
            .child(
                Icon::new(calendar_for_mount.clone())
                    .size(IconSize::Small)
                    .color(TextColor::Accent),
            )
            .child(
                IconButton::new("calendar-btn", calendar_for_mount.clone())
                    .icon_size(IconSize::XLarge)
                    .icon_color(TextColor::Muted),
            )
            .into_any_element()
    });

    cx.update(clear_icon_draws_for_test);
    app.draw(cx);
    let initial_draws = cx.read(icon_draws_for_test);
    let initial_icon = initial_draws
        .iter()
        .find(|d| {
            d.id.as_str() == "yard.calendar"
                && d.size
                    == app
                        .visual(cx)
                        .update(|window, _| IconSize::Small.rems().to_pixels(window.rem_size()))
        })
        .expect("initial Icon draw for yard.calendar")
        .clone();
    let initial_button = initial_draws
        .iter()
        .find(|d| d.id.as_str() == "yard.calendar" && d.size != initial_icon.size)
        .expect("initial IconButton draw for yard.calendar")
        .clone();
    assert_eq!(initial_icon.bytes, bundled_calendar.as_ref());
    assert_eq!(initial_button.bytes, bundled_calendar.as_ref());
    assert!(
        app.visual(cx).debug_bounds("ICON-Calendar").is_some(),
        "IconButton for yard.calendar must resolve debug selector ICON-Calendar"
    );

    for (theme_name, expected_bytes) in [
        ("Lucide Override", REPLACEMENT),
        ("Default", bundled_calendar.as_ref()),
    ] {
        cx.update(clear_icon_draws_for_test);
        app.write_settings(
            cx,
            json!({"theme": {"mode": "dark", "product_icon_theme": theme_name}}),
        );
        let draws = cx.read(icon_draws_for_test);
        for (label, baseline) in [("Icon", &initial_icon), ("IconButton", &initial_button)] {
            let redrawn = draws
                .iter()
                .find(|d| d.id.as_str() == "yard.calendar" && d.size == baseline.size)
                .unwrap_or_else(|| panic!("{theme_name}: {label} did not redraw yard.calendar"));
            assert_eq!(redrawn.bytes, expected_bytes, "{theme_name}: {label} bytes");
            assert_eq!(redrawn.size, baseline.size, "{theme_name}: {label} size");
            assert_eq!(redrawn.color, baseline.color, "{theme_name}: {label} color");
        }
    }
}
