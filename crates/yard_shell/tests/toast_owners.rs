use gpui::{AppContext, Role, TestAppContext, VisualTestContext};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    fs,
    rc::Rc,
};
use yard_settings::{FileProblem, SettingsFileProblem};
use yard_shell::{Extension, Shell, install_settings_notice};
use yard_ui::{Toast, ToastKind, ToastLayer};

fn open_shell_window(cx: &mut TestAppContext) -> gpui::WindowHandle<Shell> {
    let open =
        cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap()
}

fn draw(window: gpui::WindowHandle<Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn draw_visual(visual: &mut VisualTestContext) {
    for _ in 0..3 {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let _ = window.draw(cx);
        });
        visual.run_until_parked();
    }
}

fn show_toast(
    ext: &Extension,
    window: gpui::WindowHandle<Shell>,
    cx: &mut TestAppContext,
    toast: Toast,
) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.show_toast(toast, window, cx))
        .unwrap();
}

fn hide_toast(ext: &Extension, window: gpui::WindowHandle<Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.hide_toast(window, cx))
        .unwrap();
}

fn hide_toast_key(
    ext: &Extension,
    key: &str,
    window: gpui::WindowHandle<Shell>,
    cx: &mut TestAppContext,
) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.hide_toast_key(key, window, cx))
        .unwrap();
}

fn has_toast(visual: &mut VisualTestContext) -> bool {
    visual.update(|window, cx| yard_shell::has_toast(window, cx))
}

fn waiting_count(visual: &mut VisualTestContext) -> usize {
    visual.update(|window, cx| yard_shell::toast_waiting_count(window, cx))
}

fn alert_texts(visual: &mut VisualTestContext) -> Vec<String> {
    let tree = visual.update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
    tree.nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Alert)
        .filter_map(|(_, node)| node.label().or(node.value()).map(str::to_owned))
        .collect()
}

fn setup_extensions(
    cx: &mut TestAppContext,
) -> (
    Extension,
    Extension,
    Extension,
    gpui::WindowHandle<Shell>,
    VisualTestContext,
) {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        yard_ui::init(cx);
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
    });
    let (ext_a, ext_b, ext_c) = cx.update(|cx| {
        (
            Extension::new(cx, "ext_a").unwrap(),
            Extension::new(cx, "ext_b").unwrap(),
            Extension::new(cx, "ext_c").unwrap(),
        )
    });
    let window = open_shell_window(cx);
    let visual = VisualTestContext::from_window(window.into(), cx);
    (ext_a, ext_b, ext_c, window, visual)
}

#[derive(Default, Clone)]
struct DrawnToasts(Rc<RefCell<BTreeSet<String>>>);

impl DrawnToasts {
    fn toast(&self, kind: ToastKind, text: impl Into<String>) -> Toast {
        let text = text.into();
        let drawn = self.clone();
        Toast::localized(kind, move |_| {
            drawn.0.borrow_mut().insert(text.clone());
            text.clone().into()
        })
    }

    fn assert_visible(
        &self,
        window: gpui::WindowHandle<Shell>,
        cx: &mut TestAppContext,
        visual: &mut VisualTestContext,
        expected: Option<&str>,
    ) {
        self.0.borrow_mut().clear();
        draw(window, cx);
        let drawn = self.0.borrow();
        assert_eq!(
            drawn.iter().map(String::as_str).collect::<Vec<_>>(),
            expected.into_iter().collect::<Vec<_>>()
        );
        assert_eq!(has_toast(visual), expected.is_some());
    }
}

#[gpui::test]
fn two_extensions_with_the_same_key_keep_separate_toasts_and_replace_only_their_own(
    cx: &mut TestAppContext,
) {
    let (ext_a, ext_b, ext_c, window, mut visual) = setup_extensions(cx);
    let drawn = DrawnToasts::default();

    show_toast(
        &ext_a,
        window,
        cx,
        drawn.toast(ToastKind::Info, "a1").key("shared"),
    );
    show_toast(
        &ext_b,
        window,
        cx,
        drawn.toast(ToastKind::Info, "b1").key("shared"),
    );
    drawn.assert_visible(window, cx, &mut visual, Some("a1"));
    assert_eq!(waiting_count(&mut visual), 1);

    // Each replaces only its own toast.
    show_toast(
        &ext_a,
        window,
        cx,
        drawn.toast(ToastKind::Info, "a2").key("shared"),
    );
    drawn.assert_visible(window, cx, &mut visual, Some("a2"));
    assert_eq!(waiting_count(&mut visual), 1);

    show_toast(
        &ext_b,
        window,
        cx,
        drawn.toast(ToastKind::Info, "b2").key("shared"),
    );
    drawn.assert_visible(window, cx, &mut visual, Some("a2"));
    assert_eq!(waiting_count(&mut visual), 1);

    hide_toast(&ext_a, window, cx);
    drawn.assert_visible(window, cx, &mut visual, Some("b2"));
    assert_eq!(waiting_count(&mut visual), 0);
    hide_toast(&ext_b, window, cx);
    drawn.assert_visible(window, cx, &mut visual, None);

    // Both waiting behind a third extension's visible toast.
    show_toast(&ext_c, window, cx, drawn.toast(ToastKind::Info, "c1"));
    show_toast(
        &ext_a,
        window,
        cx,
        drawn.toast(ToastKind::Info, "a-wait").key("shared"),
    );
    show_toast(
        &ext_b,
        window,
        cx,
        drawn.toast(ToastKind::Info, "b-wait").key("shared"),
    );
    assert_eq!(waiting_count(&mut visual), 2);

    show_toast(
        &ext_a,
        window,
        cx,
        drawn.toast(ToastKind::Info, "a-wait-2").key("shared"),
    );
    show_toast(
        &ext_b,
        window,
        cx,
        drawn.toast(ToastKind::Info, "b-wait-2").key("shared"),
    );
    assert_eq!(waiting_count(&mut visual), 2);

    drawn.assert_visible(window, cx, &mut visual, Some("c1"));
    hide_toast(&ext_c, window, cx);
    drawn.assert_visible(window, cx, &mut visual, Some("a-wait-2"));
    hide_toast(&ext_a, window, cx);
    drawn.assert_visible(window, cx, &mut visual, Some("b-wait-2"));
    hide_toast(&ext_b, window, cx);
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn hide_toast_of_another_extension_leaves_the_visible_toast(cx: &mut TestAppContext) {
    let (ext_a, ext_b, _, window, mut visual) = setup_extensions(cx);
    let drawn = DrawnToasts::default();

    show_toast(
        &ext_a,
        window,
        cx,
        drawn.toast(ToastKind::Info, "owned-by-a"),
    );
    drawn.assert_visible(window, cx, &mut visual, Some("owned-by-a"));

    hide_toast(&ext_b, window, cx);
    drawn.assert_visible(window, cx, &mut visual, Some("owned-by-a"));

    hide_toast(&ext_a, window, cx);
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn hide_toast_key_removes_only_the_callers_visible_or_waiting_toast(cx: &mut TestAppContext) {
    let (ext_a, ext_b, _, window, mut visual) = setup_extensions(cx);
    let drawn = DrawnToasts::default();

    show_toast(
        &ext_a,
        window,
        cx,
        drawn.toast(ToastKind::Info, "a-visible").key("k1"),
    );
    show_toast(
        &ext_b,
        window,
        cx,
        drawn.toast(ToastKind::Info, "b-waiting-k1").key("k1"),
    );
    show_toast(
        &ext_b,
        window,
        cx,
        drawn.toast(ToastKind::Info, "b-waiting-k2").key("k2"),
    );
    drawn.assert_visible(window, cx, &mut visual, Some("a-visible"));
    assert_eq!(waiting_count(&mut visual), 2);

    // Missing and foreign keys do nothing.
    hide_toast_key(&ext_a, "missing", window, cx);
    hide_toast_key(&ext_a, "k2", window, cx);
    drawn.assert_visible(window, cx, &mut visual, Some("a-visible"));
    assert_eq!(waiting_count(&mut visual), 2);

    // Removing b's waiting toast leaves a's visible toast and b's other waiting toast.
    hide_toast_key(&ext_b, "k1", window, cx);
    drawn.assert_visible(window, cx, &mut visual, Some("a-visible"));
    assert_eq!(waiting_count(&mut visual), 1);

    // Repeating it does nothing.
    hide_toast_key(&ext_b, "k1", window, cx);
    drawn.assert_visible(window, cx, &mut visual, Some("a-visible"));
    assert_eq!(waiting_count(&mut visual), 1);

    // Removing a's visible toast promotes b-waiting-k2.
    hide_toast_key(&ext_a, "k1", window, cx);
    drawn.assert_visible(window, cx, &mut visual, Some("b-waiting-k2"));
    assert_eq!(waiting_count(&mut visual), 0);

    hide_toast_key(&ext_b, "k2", window, cx);
    drawn.assert_visible(window, cx, &mut visual, None);
}

#[gpui::test]
fn extension_using_settings_notice_key_does_not_touch_the_notice(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let broken = b"{\n  \"a\": ?\n}";
    fs::write(&path, broken).unwrap();
    let problem =
        FileProblem::Parse(yard_settings::edit::parse_object(broken).expect_err("invalid JSON"));

    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        yard_ui::init(cx);
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
        cx.set_global(SettingsFileProblem(Some(problem)));
        install_settings_notice(cx, path);
    });
    let ext = cx.update(|cx| Extension::new(cx, "ext_settings").unwrap());
    let window = open_shell_window(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        yard_ui::debug_enable_production_a11y(window, cx);
    });
    draw_visual(&mut visual);

    let notice_text =
        "settings.json has an error at line 2, column 8. Your settings are not applied.";
    assert_eq!(alert_texts(&mut visual), vec![notice_text]);
    assert_eq!(waiting_count(&mut visual), 0);

    // Showing a toast with the settings notice key must queue separately.
    show_toast(
        &ext,
        window,
        cx,
        Toast::new(ToastKind::Warning, "extension toast").key("yard_shell.settings"),
    );
    draw_visual(&mut visual);
    assert_eq!(alert_texts(&mut visual), vec![notice_text]);
    assert_eq!(waiting_count(&mut visual), 1);

    // Neither hide_toast nor hide_toast_key touches YARD's settings notice.
    hide_toast(&ext, window, cx);
    draw_visual(&mut visual);
    assert_eq!(alert_texts(&mut visual), vec![notice_text]);
    assert_eq!(waiting_count(&mut visual), 1);

    hide_toast_key(&ext, "yard_shell.settings", window, cx);
    draw_visual(&mut visual);
    assert_eq!(alert_texts(&mut visual), vec![notice_text]);
    assert_eq!(waiting_count(&mut visual), 0);

    // Clearing the settings problem still hides the notice.
    cx.update(|cx| cx.set_global(SettingsFileProblem(None)));
    draw_visual(&mut visual);
    assert!(!has_toast(&mut visual));
}

#[gpui::test]
fn owners_and_keys_are_separate_in_two_windows(cx: &mut TestAppContext) {
    let (ext_a, ext_b, _, first, mut first_visual) = setup_extensions(cx);
    let second = open_shell_window(cx);
    let mut second_visual = VisualTestContext::from_window(second.into(), cx);
    let drawn = DrawnToasts::default();

    show_toast(
        &ext_a,
        first,
        cx,
        drawn.toast(ToastKind::Info, "w1-a").key("k"),
    );
    show_toast(
        &ext_b,
        first,
        cx,
        drawn.toast(ToastKind::Info, "w1-b").key("k"),
    );
    show_toast(
        &ext_a,
        second,
        cx,
        drawn.toast(ToastKind::Info, "w2-a").key("k"),
    );

    drawn.assert_visible(first, cx, &mut first_visual, Some("w1-a"));
    drawn.assert_visible(second, cx, &mut second_visual, Some("w2-a"));

    hide_toast_key(&ext_a, "k", first, cx);
    drawn.assert_visible(first, cx, &mut first_visual, Some("w1-b"));
    drawn.assert_visible(second, cx, &mut second_visual, Some("w2-a"));

    hide_toast(&ext_b, second, cx);
    drawn.assert_visible(second, cx, &mut second_visual, Some("w2-a"));
}

#[gpui::test]
fn action_that_hides_its_own_toast_or_shows_another_keeps_present_result(cx: &mut TestAppContext) {
    let (ext, _, _, window, mut visual) = setup_extensions(cx);
    let enqueue_ext = ext.clone();
    let enqueued = Rc::new(Cell::new(0));
    let ran = enqueued.clone();
    let waiting_ran = Rc::new(Cell::new(0));
    let waiting = waiting_ran.clone();

    show_toast(
        &ext,
        window,
        cx,
        Toast::new(ToastKind::Info, "first").action("enqueue", move |window, cx| {
            ran.set(ran.get() + 1);
            enqueue_ext.show_toast(
                Toast::new(ToastKind::Warning, "enqueued by action"),
                window,
                cx,
            );
        }),
    );
    show_toast(
        &ext,
        window,
        cx,
        Toast::new(ToastKind::Info, "already waiting")
            .action("Waiting", move |_, _| waiting.set(waiting.get() + 1)),
    );
    draw(window, cx);

    let action = visual.debug_bounds("TOAST-ACTION").unwrap();
    visual.simulate_click(action.center(), Default::default());
    draw(window, cx);
    assert!(has_toast(&mut visual));
    assert!(
        visual.debug_bounds("TOAST-ACTION").is_some(),
        "already waiting toast goes first"
    );
    assert_eq!(enqueued.get(), 1);
    assert_eq!(waiting_ran.get(), 0);

    let waiting_action = visual.debug_bounds("TOAST-ACTION").unwrap();
    visual.simulate_click(waiting_action.center(), Default::default());
    draw(window, cx);
    assert_eq!(waiting_ran.get(), 1);
    assert!(has_toast(&mut visual), "action toast goes last");
    assert!(visual.debug_bounds("TOAST-ACTION").is_none());

    let hide_ext = ext.clone();
    hide_toast(&ext, window, cx);
    show_toast(
        &ext,
        window,
        cx,
        Toast::new(ToastKind::Error, "hide")
            .action("hide", move |window, cx| hide_ext.hide_toast(window, cx)),
    );
    show_toast(&ext, window, cx, Toast::new(ToastKind::Info, "after hide"));
    draw(window, cx);

    let action = visual.debug_bounds("TOAST-ACTION").unwrap();
    visual.simulate_click(action.center(), Default::default());
    draw(window, cx);
    assert!(has_toast(&mut visual), "reentrant hide promotes only once");
    hide_toast(&ext, window, cx);
    assert!(!has_toast(&mut visual));
}

#[gpui::test]
fn yard_ui_hide_owned_and_unowned_hide_key_are_distinct(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let layer = cx.new(|_| ToastLayer::new());

    cx.update_entity(&layer, |layer, cx| {
        layer.show_toast(Toast::new(ToastKind::Info, "unowned").key("k"), cx);
        layer.show_toast(
            Toast::new(ToastKind::Info, "alpha").owner("alpha").key("k"),
            cx,
        );
        layer.show_toast(
            Toast::new(ToastKind::Info, "beta").owner("beta").key("k"),
            cx,
        );
        assert_eq!(layer.waiting_count(), 2);

        // hide_owned with None closes only if the visible toast belongs to that owner.
        layer.hide_owned("alpha", None, cx);
        assert!(layer.has_active_toast());
        assert_eq!(layer.waiting_count(), 2);

        // hide_owned with Some(key) removes only that owner's toast.
        layer.hide_owned("alpha", Some("k"), cx);
        assert!(layer.has_active_toast());
        assert_eq!(layer.waiting_count(), 1);

        // hide_key targets the unowned toast with key "k", promoting beta.
        layer.hide_key("k", cx);
        assert!(layer.has_active_toast());
        assert_eq!(layer.waiting_count(), 0);

        // hide_owned("beta", None) now closes beta.
        layer.hide_owned("beta", None, cx);
        assert!(!layer.has_active_toast());
    });
}
