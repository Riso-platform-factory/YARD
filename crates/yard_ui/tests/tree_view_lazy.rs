#[path = "support/tree_view_part_b.rs"]
mod support;
#[path = "support/text_area_text_system.rs"]
#[allow(dead_code)]
mod text_system;

use gpui::{Modifiers, TestAppContext, VisualTestContext};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use support::{
    Event, TreeEntity, advance, bounds, draw, fixture, focus, init_scale_settings, lazy, leaf,
    press_key, scripted_loader, show, visible,
};
use yard_ui::TreeSelectionMode::None as NoSelection;

const LOAD_DELAY: Duration = Duration::from_secs(1);

fn expand(visual: &mut VisualTestContext, tree: &TreeEntity) {
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.expand(&1, cx)));
    draw(visual);
}

#[gpui::test]
fn lazy_expansion_shows_localized_loading_and_caches_the_result(cx: &mut TestAppContext) {
    let shaped = Arc::new(Mutex::new(Vec::new()));
    let mut app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(text_system::TestTextSystem::RecordShaping(shaped.clone())),
    );
    let settings = app.update(|cx| {
        let settings = init_scale_settings(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        settings
    });
    let _settings = settings;
    let (loader, loads) = scripted_loader([(LOAD_DELAY, Ok(vec![leaf(2), leaf(3)]))]);
    let (tree, events, _subscription) = fixture(&mut app, vec![lazy(1)], NoSelection, Some(loader));
    let mut visual = show(&mut app, &tree, 160.);

    assert!(loads.started.borrow().is_empty());
    expand(&mut visual, &tree);
    expand(&mut visual, &tree);
    assert_eq!(*loads.started.borrow(), [1]);
    assert_eq!(visible(&visual, &tree), [Some(1), None]);
    assert!(shaped.lock().unwrap().iter().any(|text| text == "Loading…"));

    shaped.lock().unwrap().clear();
    let task = visual.update(|_, cx| {
        yard_settings::write_value(cx, "language", "locale", serde_json::json!("vi"))
    });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    visual.update(|_, cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    visual.run_until_parked();
    assert_eq!(
        slot.borrow_mut().take().expect("task did not complete"),
        yard_settings::WriteOutcome::Written
    );
    draw(&mut visual);
    assert!(
        shaped
            .lock()
            .unwrap()
            .iter()
            .any(|text| text == "Đang tải…")
    );

    advance(&app, &mut visual, LOAD_DELAY);
    assert_eq!(visible(&visual, &tree), [Some(1), Some(2), Some(3)]);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.collapse(&1, cx)));
    expand(&mut visual, &tree);
    assert_eq!(*loads.started.borrow(), [1]);
    assert_eq!(visible(&visual, &tree), [Some(1), Some(2), Some(3)]);
    let loaded: Vec<_> = events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            Event::ChildrenLoaded { id, count } => Some((*id, *count)),
            _ => None,
        })
        .collect();
    assert_eq!(loaded, [(1, 2)]);
}

#[gpui::test]
fn empty_result_keeps_a_branch_without_a_placeholder_or_second_load(cx: &mut TestAppContext) {
    let (loader, loads) = scripted_loader([(LOAD_DELAY, Ok(vec![]))]);
    let (tree, events, _subscription) = fixture(cx, vec![lazy(1)], NoSelection, Some(loader));
    let mut visual = show(cx, &tree, 100.);
    expand(&mut visual, &tree);
    advance(cx, &mut visual, LOAD_DELAY);
    assert_eq!(visible(&visual, &tree), [Some(1)]);
    assert!(visual.debug_bounds("tree/disclosure/0").is_some());
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| matches!(event, Event::ChildrenLoaded { id: 1, count: 0 }))
    );
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.collapse(&1, cx)));
    expand(&mut visual, &tree);
    assert_eq!(*loads.started.borrow(), [1]);
}

#[gpui::test]
fn failed_placeholder_retries_by_click_enter_and_space(cx: &mut TestAppContext) {
    for gesture in ["click", "enter", "space"] {
        let mut app = cx.new_app();
        let (loader, loads) = scripted_loader([
            (LOAD_DELAY, Err("child-load-error".into())),
            (LOAD_DELAY, Ok(vec![leaf(2)])),
        ]);
        let (tree, events, _subscription) =
            fixture(&mut app, vec![lazy(1), leaf(3)], NoSelection, Some(loader));
        let mut visual = show(&mut app, &tree, 120.);
        focus(&mut visual, &tree);
        press_key(&mut visual, "home");
        expand(&mut visual, &tree);
        advance(&app, &mut visual, LOAD_DELAY);
        assert_eq!(visible(&visual, &tree), [Some(1), None, Some(3)]);
        assert_eq!(
            events
                .borrow()
                .iter()
                .filter(|event| matches!(event, Event::LoadFailed { id: 1 }))
                .count(),
            1
        );
        let retry = bounds(&mut visual, "tree/error/1").center();
        if gesture == "click" {
            visual.simulate_click(retry, Modifiers::default());
            draw(&mut visual);
        } else {
            press_key(&mut visual, "down");
            press_key(&mut visual, gesture);
        }
        assert_eq!(*loads.started.borrow(), [1, 1], "{gesture}");
        assert!(visual.debug_bounds("tree/error/1").is_none());
        advance(&app, &mut visual, LOAD_DELAY);
        assert_eq!(
            visible(&visual, &tree),
            [Some(1), Some(2), Some(3)],
            "{gesture}"
        );
        assert!(
            events
                .borrow()
                .iter()
                .any(|event| matches!(event, Event::ChildrenLoaded { id: 1, count: 1 }))
        );
        assert!(
            !events
                .borrow()
                .iter()
                .any(|event| matches!(event, Event::Activated { .. }))
        );
    }
}

#[gpui::test]
fn collapse_and_reload_cancel_inflight_work_and_ignore_stale_children(cx: &mut TestAppContext) {
    let slow = Duration::from_secs(10);
    let (loader, loads) = scripted_loader([
        (slow, Ok(vec![leaf(90)])),
        (slow, Ok(vec![leaf(91)])),
        (LOAD_DELAY, Ok(vec![leaf(2)])),
    ]);
    let (tree, events, _subscription) = fixture(cx, vec![lazy(1)], NoSelection, Some(loader));
    let mut visual = show(cx, &tree, 120.);
    expand(&mut visual, &tree);
    visual.update(|_, cx| tree.update(cx, |tree, cx| tree.collapse(&1, cx)));
    draw(&mut visual);
    assert_eq!(visible(&visual, &tree), [Some(1)]);
    advance(cx, &mut visual, slow);
    assert!(loads.finished.borrow().is_empty());
    assert_eq!(visible(&visual, &tree), [Some(1)]);
    assert!(!visual.read(|cx| tree.read(cx).is_expanded(&1)));

    expand(&mut visual, &tree);
    visual.update(|_, cx| {
        tree.update(cx, |tree, cx| {
            tree.reload_children(&1, cx);
        })
    });
    draw(&mut visual);
    assert_eq!(*loads.started.borrow(), [1, 1, 1]);
    assert_eq!(visible(&visual, &tree), [Some(1), None]);

    advance(cx, &mut visual, LOAD_DELAY);
    assert_eq!(visible(&visual, &tree), [Some(1), Some(2)]);
    advance(cx, &mut visual, slow);
    assert_eq!(
        *loads.finished.borrow(),
        [1],
        "superseded tasks must be cancelled"
    );
    assert_eq!(visible(&visual, &tree), [Some(1), Some(2)]);
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|event| matches!(event, Event::ChildrenLoaded { id: 1, count: 1 }))
            .count(),
        1
    );
    assert!(
        !events
            .borrow()
            .iter()
            .any(|event| matches!(event, Event::LoadFailed { .. }))
    );
}
