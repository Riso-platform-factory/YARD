//! Contract check for the UI gallery's icon page (#64 part B, "Gallery" in
//! `docs/src/development/icon-set.md`): `IconPage` draws a bounded fixed
//! selection of icons rather than iterating every icon in `IconName::ALL`.
//!
//! Kept in its own integration test file so its `tracing` subscriber never
//! races with another test on `yard_ui::icon`'s trace callsite cache.
//!
//! Assumed seams:
//! - `UI_GALLERY=icon` mounts `ui_gallery`'s icon page via `ui_gallery::init`.
//! - `yard_ui::Icon` emits a `tracing::trace!` event with message
//!   `"rendering icon"` and field `id = %self.id` (target `yard_ui::icon::paint`).

use gpui::{AnyWindowHandle, Bounds, TestAppContext, WindowBounds, point, px, size};
use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Arc, Mutex},
};
use yard_ui::IconName;

/// Fixed Zed icons expected on `ui_gallery`'s icon page.
const EXPECTED_GALLERY_ZED_IDS: [&str; 10] = [
    "yard.arrow_down",
    "yard.check",
    "yard.chevron_right",
    "yard.close",
    "yard.ellipsis",
    "yard.info",
    "yard.menu",
    "yard.plus",
    "yard.threads_sidebar_left_open",
    "yard.warning",
];

/// Fixed Lucide icons expected on `ui_gallery`'s icon page.
const EXPECTED_GALLERY_LUCIDE_IDS: [&str; 10] = [
    "yard.alarm_clock",
    "yard.badge_plus",
    "yard.bell",
    "yard.brain_circuit",
    "yard.calendar",
    "yard.database",
    "yard.inbox",
    "yard.search",
    "yard.settings",
    "yard.star",
];

/// Upper bound on distinct icons shown on the gallery's icon page.
const MAX_GALLERY_ICONS: usize = 64;
/// Upper bound on total icon draws in one frame of the gallery's icon page
/// (e.g. sizes x selection + color strip + name list).
const MAX_GALLERY_ICON_DRAWS: usize = MAX_GALLERY_ICONS * 10;

#[derive(Default)]
struct DrawnIcons {
    total: usize,
    distinct: BTreeSet<String>,
}

#[derive(Clone, Default)]
struct IconDrawTrace(Arc<Mutex<DrawnIcons>>);

#[derive(Default)]
struct IconEventVisitor {
    message: Option<String>,
    id: Option<String>,
}

impl tracing::field::Visit for IconEventVisitor {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        match field.name() {
            "message" => self.message = Some(value.to_owned()),
            "id" => self.id = Some(value.to_owned()),
            _ => {}
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "message" => self.message = Some(format!("{value:?}")),
            "id" => self.id = Some(format!("{value:?}")),
            _ => {}
        }
    }
}

impl tracing::Subscriber for IconDrawTrace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_ui::icon")
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if !event.metadata().target().starts_with("yard_ui::icon") {
            return;
        }
        let mut visitor = IconEventVisitor::default();
        event.record(&mut visitor);
        if visitor.message.as_deref() == Some("rendering icon")
            && let Some(id) = visitor.id
        {
            let mut drawn = self.0.lock().unwrap();
            drawn.total += 1;
            drawn.distinct.insert(id);
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[gpui::test]
fn icon_page_shows_a_bounded_fixed_selection_not_every_icon(cx: &mut TestAppContext) {
    if std::env::var("UI_GALLERY_ICON_PAGE_CHILD").is_err() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "icon_page_shows_a_bounded_fixed_selection_not_every_icon",
                "--nocapture",
            ])
            .env("UI_GALLERY_ICON_PAGE_CHILD", "1")
            .env("UI_GALLERY", "icon")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "UI_GALLERY=icon child failed:\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    cx.update(yard_ui::init);
    let trace = IconDrawTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        cx.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "ui_gallery").unwrap();
            ui_gallery::init(cx, &ext);
        });
        let options = gpui::WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(1280.), px(1200.)),
            ))),
            ..gpui::WindowOptions::default()
        };
        let window = {
            let __yard_open = cx.update(|cx| cx.open_window(options, yard_shell::new_shell));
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
    });

    let drawn = trace.0.lock().unwrap();
    assert!(
        !drawn.distinct.is_empty(),
        "UI_GALLERY=icon must draw at least one icon"
    );
    assert!(
        drawn.distinct.len() <= MAX_GALLERY_ICONS,
        "UI_GALLERY=icon drew {} distinct icons (limit {MAX_GALLERY_ICONS}); the icon page must show a fixed selection, not the full icon set",
        drawn.distinct.len()
    );
    assert!(
        drawn.distinct.len() < IconName::ALL.len(),
        "UI_GALLERY=icon drew all {} icons from IconName::ALL; the icon page must show a fixed selection, not every icon",
        IconName::ALL.len()
    );
    assert!(
        drawn.total <= MAX_GALLERY_ICON_DRAWS,
        "UI_GALLERY=icon drew {} total icons (limit {MAX_GALLERY_ICON_DRAWS})",
        drawn.total
    );
}

#[gpui::test]
fn icon_page_draws_exact_fixed_selection_of_zed_and_lucide_icons(cx: &mut TestAppContext) {
    if std::env::var("UI_GALLERY_ICON_PAGE_CHILD").is_err() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "icon_page_draws_exact_fixed_selection_of_zed_and_lucide_icons",
                "--nocapture",
            ])
            .env("UI_GALLERY_ICON_PAGE_CHILD", "1")
            .env("UI_GALLERY", "icon")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "UI_GALLERY=icon child failed:\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let assets_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .join("crates/yard_ui/assets");
    let zed_dir = assets_dir.join("icons");
    let lucide_dir = assets_dir.join("lucide");

    let mut expected_zed = BTreeSet::new();
    for id in EXPECTED_GALLERY_ZED_IDS {
        let stem = id.strip_prefix("yard.").unwrap();
        assert!(
            zed_dir.join(format!("{stem}.svg")).is_file(),
            "expected Zed icon {id} in {}",
            zed_dir.display()
        );
        assert!(
            !lucide_dir.join(format!("{stem}.svg")).exists(),
            "expected Zed icon {id} not to live in {}",
            lucide_dir.display()
        );
        expected_zed.insert(id.to_owned());
    }

    let mut expected_lucide = BTreeSet::new();
    for id in EXPECTED_GALLERY_LUCIDE_IDS {
        let stem = id.strip_prefix("yard.").unwrap();
        assert!(
            lucide_dir.join(format!("{stem}.svg")).is_file(),
            "expected Lucide icon {id} in {}",
            lucide_dir.display()
        );
        assert!(
            !zed_dir.join(format!("{stem}.svg")).exists(),
            "expected Lucide icon {id} not to live in {}",
            zed_dir.display()
        );
        expected_lucide.insert(id.to_owned());
    }
    assert!(!expected_zed.is_empty());
    assert!(!expected_lucide.is_empty());

    let expected: BTreeSet<String> = expected_zed.union(&expected_lucide).cloned().collect();

    cx.update(yard_ui::init);
    let trace = IconDrawTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        cx.update(|cx| {
            let ext = yard_shell::Extension::new(cx, "ui_gallery").unwrap();
            ui_gallery::init(cx, &ext);
        });
        let options = gpui::WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(1280.), px(1200.)),
            ))),
            ..gpui::WindowOptions::default()
        };
        let window = {
            let __yard_open = cx.update(|cx| cx.open_window(options, yard_shell::new_shell));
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
    });

    let drawn = trace.0.lock().unwrap();
    assert_eq!(
        drawn.distinct, expected,
        "UI_GALLERY=icon must draw the exact fixed Zed + Lucide selection"
    );
    assert!(
        drawn.distinct.intersection(&expected_zed).count() == expected_zed.len(),
        "UI_GALLERY=icon must include all expected Zed icons"
    );
    assert!(
        drawn.distinct.intersection(&expected_lucide).count() == expected_lucide.len(),
        "UI_GALLERY=icon must include all expected Lucide icons"
    );
}
