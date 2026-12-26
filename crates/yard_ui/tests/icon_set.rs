//! Contract checks for the new `IconName` variants added in #64 part B
//! (`docs/src/development/icon-set.md`): PascalCase variant identifiers
//! (`IconName::Ellipsis`, `IconName::ArrowDown01`, Lucide variants), their
//! `yard.<snake>` ids and `icons/<snake>.svg` paths, identical-drawing pairs
//! (`Clock` / `Clock4`), and `IconButton` debug-selector lookup.
//!
//! Assumed seams:
//! - Public `yard_ui::IconName` variants converted from snake_case file stems
//!   to PascalCase (`Ellipsis`, `ArrowDown01`, `ArrowDown10`, `AArrowDown`,
//!   `Calendar`, `AlarmClock`, `BadgePlus`, `Inbox`, `Database`,
//!   `BrainCircuit`, `Clock`, `Clock4`).
//! - `IconName::path(self) -> &'static str`, `IconId::from(IconName)`,
//!   `yard_ui::icon_id(cx, id)`, `yard_ui::Assets`, and `yard_ui::IconButton`
//!   emitting `ICON-<VariantName>` debug selectors for built-in icons.

use gpui::{
    AnyWindowHandle, AppContext, AssetSource, Bounds, IntoElement, ParentElement, TestAppContext,
    WindowBounds, point, px, size,
};
use std::{fs, path::Path};
use yard_ui::{Assets, IconButton, IconId, IconName, icon_id, v_flex};

#[gpui::test]
fn pascal_case_variants_ellipsis_and_lucide_resolve_by_id_and_path(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);

    let cases: &[(IconName, &str, &str, &str)] = &[
        (
            IconName::Ellipsis,
            "yard.ellipsis",
            "icons/ellipsis.svg",
            "assets/icons/ellipsis.svg",
        ),
        (
            IconName::ChevronLeft,
            "yard.chevron_left",
            "icons/chevron_left.svg",
            "assets/icons/chevron_left.svg",
        ),
        (
            IconName::ArrowDown01,
            "yard.arrow_down_0_1",
            "icons/arrow_down_0_1.svg",
            "assets/lucide/arrow_down_0_1.svg",
        ),
        (
            IconName::ArrowDown10,
            "yard.arrow_down_1_0",
            "icons/arrow_down_1_0.svg",
            "assets/lucide/arrow_down_1_0.svg",
        ),
        (
            IconName::AArrowDown,
            "yard.a_arrow_down",
            "icons/a_arrow_down.svg",
            "assets/lucide/a_arrow_down.svg",
        ),
        (
            IconName::Calendar,
            "yard.calendar",
            "icons/calendar.svg",
            "assets/lucide/calendar.svg",
        ),
        (
            IconName::AlarmClock,
            "yard.alarm_clock",
            "icons/alarm_clock.svg",
            "assets/lucide/alarm_clock.svg",
        ),
        (
            IconName::BadgePlus,
            "yard.badge_plus",
            "icons/badge_plus.svg",
            "assets/lucide/badge_plus.svg",
        ),
        (
            IconName::Inbox,
            "yard.inbox",
            "icons/inbox.svg",
            "assets/lucide/inbox.svg",
        ),
        (
            IconName::Database,
            "yard.database",
            "icons/database.svg",
            "assets/lucide/database.svg",
        ),
        (
            IconName::BrainCircuit,
            "yard.brain_circuit",
            "icons/brain_circuit.svg",
            "assets/lucide/brain_circuit.svg",
        ),
        (
            IconName::Clock,
            "yard.clock",
            "icons/clock.svg",
            "assets/lucide/clock.svg",
        ),
        (
            IconName::Clock4,
            "yard.clock_4",
            "icons/clock_4.svg",
            "assets/lucide/clock_4.svg",
        ),
    ];

    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    cx.read(|cx| {
        for &(variant, expected_id, expected_path, disk_rel) in cases {
            assert_eq!(variant.path(), expected_path, "{variant:?}");
            let from_variant = IconId::from(variant);
            assert_eq!(from_variant.as_str(), expected_id, "{variant:?}");
            assert_eq!(
                icon_id(cx, expected_id),
                Some(from_variant),
                "icon_id(cx, {expected_id:?})"
            );
            let loaded = Assets
                .load(expected_path)
                .unwrap()
                .unwrap_or_else(|| panic!("Assets::load({expected_path:?}) returned None"));
            let disk = fs::read(manifest_dir.join(disk_rel)).unwrap();
            assert_eq!(loaded.as_ref(), disk.as_slice(), "{expected_path}");
        }
    });

    // Identical drawings keep separate names/ids while sharing identical bytes.
    assert_ne!(
        IconId::from(IconName::Clock),
        IconId::from(IconName::Clock4)
    );
    assert_eq!(
        Assets.load(IconName::Clock.path()).unwrap().unwrap(),
        Assets.load(IconName::Clock4.path()).unwrap().unwrap(),
    );
}

struct Buttons;

impl gpui::Render for Buttons {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        v_flex()
            .child(IconButton::new("close", IconName::Close))
            .child(IconButton::new("ellipsis", IconName::Ellipsis))
            .child(IconButton::new("calendar", IconName::Calendar))
            .child(IconButton::new("arrow", IconName::ArrowDown01))
    }
}

#[gpui::test]
fn icon_button_resolves_debug_selector_for_zed_ellipsis_and_lucide_icons(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let options = gpui::WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.), px(0.)),
            size(px(400.), px(400.)),
        ))),
        ..gpui::WindowOptions::default()
    };
    let window = {
        let __yard_open = cx.update(|cx| cx.open_window(options, |_, cx| cx.new(|_| Buttons)));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    let handle = AnyWindowHandle::from(window);
    handle
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(handle, cx);
    for selector in [
        "ICON-Close",
        "ICON-Ellipsis",
        "ICON-Calendar",
        "ICON-ArrowDown01",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "IconButton must expose debug selector {selector}"
        );
    }
}
