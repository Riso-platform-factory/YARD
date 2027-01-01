//! Spelling menu regressions, including events delivered before the next frame.
//! 1. Left mouse-down on `Ignore` while loading must never turn into a
//!    replacement when suggestions arrive before mouse-up at the same spot.
//! 2. An `en-US` -> `vi-VN` -> `en-US` language round trip while the menu stays
//!    open must invalidate the old suggestion, `Ignore`, and `Learn in this app`.
//! 3. Pressing `End` while loading with nine extension rows in a 640x480 window
//!    must keep the selected row within the menu's visible bounds after
//!    suggestions arrive, and `Enter` must act on that visible row.
//! 4. A 7-grapheme-limited `TextInput` must omit `spelling` for `speling` while
//!    offering a correction that fits.
//! 5. The Vietnamese failed-Learn toast text must read
//!    `"Không thể thêm từ vào từ điển của ứng dụng."`
//!
//! # Assumed API and seams
//! - Existing `yard_ui` menu seams: `Menu::a11y_nodes`, `render_menu_overlay`,
//!   and debug selectors `"menu-surface"` and `"menu-row-{index}"`.
//! - Existing `yard_ui` text-input and spellcheck seams: `TextInput::max_length`,
//!   `TextInput::extend_context_menu`, `TextInput::spellcheck`,
//!   `TextInput::set_spellcheck`, `SpellcheckBackend::memory`,
//!   `SpellcheckBackend::pause_worker`, `set_spellcheck_backend`,
//!   `set_spellcheck_data_dir`, and `set_spellcheck_error_handler`.
//! - Localized toast copy seam: `yard_i18n::t(cx, "yard_ui.spellcheck_learn_failed")`
//!   (the key used by `yard_shell`'s `install_spellcheck_error_toast`, because
//!   `yard_ui` integration tests do not depend on `yard_shell`).

#[allow(dead_code)]
#[path = "support/spellcheck_menu.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/text_input_state_platform.rs"]
mod platform;

use gpui::{Modifiers, MouseButton, SharedString, TestAppContext, px, size};
use std::{cell::RefCell, fs, rc::Rc};
use support::*;
use tempfile::TempDir;
use yard_ui::{SpellcheckBackend, SpellcheckError, TextInput, set_spellcheck_error_handler};

const ROW_SELECTORS: [&str; 32] = [
    "menu-row-0",
    "menu-row-1",
    "menu-row-2",
    "menu-row-3",
    "menu-row-4",
    "menu-row-5",
    "menu-row-6",
    "menu-row-7",
    "menu-row-8",
    "menu-row-9",
    "menu-row-10",
    "menu-row-11",
    "menu-row-12",
    "menu-row-13",
    "menu-row-14",
    "menu-row-15",
    "menu-row-16",
    "menu-row-17",
    "menu-row-18",
    "menu-row-19",
    "menu-row-20",
    "menu-row-21",
    "menu-row-22",
    "menu-row-23",
    "menu-row-24",
    "menu-row-25",
    "menu-row-26",
    "menu-row-27",
    "menu-row-28",
    "menu-row-29",
    "menu-row-30",
    "menu-row-31",
];

fn row_selector(index: usize) -> &'static str {
    ROW_SELECTORS[index]
}

fn five_suggestion_backend() -> SpellcheckBackend {
    let backend = memory(&["en-US", "vi-VN"]);
    backend.set_preferred_languages(&["en-US", "vi-VN"]);
    backend.misspell(
        "en-US",
        "speling",
        &["alpha", "beta", "gamma", "delta", "epsilon"],
    );
    backend.misspell("vi-VN", "speling", &["sua"]);
    backend
}

mod before_redraw {
    use super::{Host, TIMEOUT, five_suggestion_backend, language, platform};
    use gpui::{
        AppContext as _, AsyncWindowContext, Entity, Focusable as _, Modifiers, PaddedBool32,
        Pixels, Point, WindowOptions,
        accesskit::{Action, Node, NodeId},
        point, px,
    };
    use std::{sync::mpsc::Sender, time::Instant};
    use yard_ui::{Menu, SPELLCHECK_DELAY, TextInput};

    const LOADING: &str = "Loading spelling suggestions…";

    // TestAppContext redraws dirty windows when it flushes effects. The probe lets
    // the suggestion task finish while GPUI still dispatches to the loading frame.
    struct Fixture {
        probe: platform::WindowProbe,
        cx: AsyncWindowContext,
        input: Entity<TextInput>,
    }

    impl Fixture {
        fn draw(&mut self) -> bool {
            self.cx
                .update(|window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                    window
                        .painted_underlines()
                        .iter()
                        .any(|line| line.wavy == PaddedBool32::from(true))
                })
                .unwrap()
        }

        fn drawn_row(&self, label: &str) -> (NodeId, Node) {
            self.probe
                .a11y_tree()
                .nodes
                .into_iter()
                .find(|(_, row)| row.label() == Some(label))
                .unwrap_or_else(|| panic!("missing drawn row {label:?}"))
        }

        fn center(&self, label: &str) -> Point<Pixels> {
            let bounds = self.drawn_row(label).1.bounds().unwrap();
            point(
                px((bounds.x0 + bounds.x1) as f32 / 2.),
                px((bounds.y0 + bounds.y1) as f32 / 2.),
            )
        }

        async fn load_suggestions(&mut self, pause: Sender<()>) {
            drop(pause);
            let deadline = Instant::now() + TIMEOUT;
            loop {
                self.probe.settle(&self.cx).await;
                let (_, _, rows) = self
                    .cx
                    .update(|w, cx| Menu::a11y_nodes(w, cx).unwrap())
                    .unwrap();
                if rows[1].1.label() == Some("beta") {
                    assert_eq!(rows[2].1.label(), Some("gamma"));
                    assert_eq!(rows[5].1.label(), Some("Ignore"));
                    assert!(self.drawn_row(LOADING).1.is_disabled());
                    break;
                }
                assert!(Instant::now() < deadline, "waiting for suggestions");
            }
        }

        async fn assert_ignored(&mut self) {
            self.probe.settle(&self.cx).await;
            self.cx
                .update(|w, cx| {
                    assert_eq!(self.input.read(cx).text(), "speling");
                    assert!(Menu::a11y_nodes(w, cx).is_none());
                })
                .unwrap();
            assert!(!self.draw(), "Ignore should remove the spelling underline");
        }
    }

    fn with_loading_menu(test: impl AsyncFnOnce(&mut Fixture, Sender<()>) + 'static) {
        let backend = five_suggestion_backend();
        let installed = backend.clone();
        platform::run_with_text_input_probe(
            move |cx| {
                yard_settings::init(cx);
                yard_i18n::init(cx);
                yard_i18n::set_system_locale_for_tests(cx, None);
                yard_ui::init(cx);
                yard_ui::register_text_menu_provider(cx);
                yard_ui::bind_text_input_keys(cx);
                yard_ui::set_spellcheck_backend(cx, installed);
            },
            move |probe, mut cx| async move {
                let handle = cx
                    .update(|cx| {
                        cx.open_window(WindowOptions::default(), |window, cx| {
                            cx.new(|cx| Host {
                                root: cx.focus_handle(),
                                editor: cx.new(|cx| {
                                    TextInput::new(window, cx).spellcheck(language("en-US"))
                                }),
                                outside: cx.focus_handle(),
                                outside_clicks: Default::default(),
                            })
                        })
                    })
                    .await
                    .unwrap();
                probe.activate_a11y();
                let (input, cx) = handle
                    .update(&mut cx, |host, window, cx| {
                        host.editor.focus_handle(cx).focus(window, cx);
                        host.editor
                            .update(cx, |input, cx| input.set_text("speling", cx));
                        (host.editor.clone(), window.to_async(cx))
                    })
                    .unwrap();
                let mut fixture = Fixture { probe, cx, input };
                let deadline = Instant::now() + TIMEOUT;
                while !fixture.draw() {
                    assert!(Instant::now() < deadline, "waiting for spelling underline");
                    fixture
                        .probe
                        .advance_clock(SPELLCHECK_DELAY, &fixture.cx)
                        .await;
                }
                let pause = backend.pause_worker();
                fixture.probe.key("shift-f10");
                fixture.probe.settle(&fixture.cx).await;
                fixture.draw();
                assert!(fixture.drawn_row("Ignore").1.supports_action(Action::Click));
                test(&mut fixture, pause).await;
            },
        );
    }

    #[test]
    fn mouse_release_on_ignore_accepts_the_word() {
        with_loading_menu(async |f, pause| {
            let at = f.center("Ignore");
            f.probe.mouse_down(at, 1, Modifiers::default());
            f.draw();
            f.load_suggestions(pause).await;
            f.probe.mouse_up(at, 1, Modifiers::default());
            f.assert_ignored().await;
        });
    }

    #[test]
    fn accessibility_click_on_ignore_accepts_the_word() {
        with_loading_menu(async |f, pause| {
            let (ignore, _) = f.drawn_row("Ignore");
            f.load_suggestions(pause).await;
            f.probe.a11y_action(Action::Click, ignore);
            f.assert_ignored().await;
        });
    }

    #[test]
    fn accessibility_click_on_removed_loading_row_leaves_menu_open() {
        with_loading_menu(async |f, pause| {
            let (loading, _) = f.drawn_row(LOADING);
            f.load_suggestions(pause).await;
            f.probe.a11y_action(Action::Click, loading);
            f.probe.settle(&f.cx).await;
            f.cx.update(|w, cx| {
                assert!(Menu::a11y_nodes(w, cx).is_some());
                assert_eq!(f.input.read(cx).text(), "speling");
            })
            .unwrap();
            assert!(f.draw(), "word should still be marked");
        });
    }

    #[test]
    fn hover_selects_the_drawn_learn_row() {
        with_loading_menu(async |f, pause| {
            let at = f.center("Learn in this app");
            f.load_suggestions(pause).await;
            f.probe.mouse_move(at, None, Modifiers::default());
            f.cx.update(|w, cx| {
                let (_, menu, rows) = Menu::a11y_nodes(w, cx).unwrap();
                let selected = menu.active_descendant().unwrap();
                let (_, row) = rows.iter().find(|(id, _)| *id == selected).unwrap();
                assert_eq!(row.label(), Some("Learn in this app"));
            })
            .unwrap();
        });
    }
}

#[gpui::test]
fn mouse_down_on_ignore_while_loading_never_replaces_when_suggestions_arrive(
    cx: &mut TestAppContext,
) {
    let backend = five_suggestion_backend();
    let mut h = MenuHarness::open(cx, backend.clone(), |window, cx| {
        TextInput::new(window, cx).spellcheck(language("en-US"))
    });
    let input = h.entity.clone();
    h.focus_editor();
    wait_for_input_ready(&mut h, "en-US");

    h.update(|e, _, cx| e.set_text("speling", cx));
    advance_for_check(&mut h.view);
    wait_until_visual(&mut h.view, "speling underline", |view| {
        wavy_underlines(view).len() == 1
    });

    let pause = backend.pause_worker();
    let word_pt = input_word_point(&mut h.view, &input, "editor-host", "speling");
    h.right_click(word_pt);
    h.assert_menu_open();

    let loading_items = h.menu_items();
    assert!(!loading_items[0].enabled, "row 0 must be the loading row");
    assert_eq!(loading_items[1].label, "Ignore");
    let ignore_pt = h
        .view
        .debug_bounds(row_selector(loading_items[1].index))
        .expect("Ignore row bounds while loading")
        .center();

    // Start a left press on Ignore before suggestions arrive.
    h.view
        .simulate_mouse_down(ignore_pt, MouseButton::Left, Modifiers::default());
    h.draw();

    // Let the five suggestions arrive and redraw so row 1 becomes "beta".
    drop(pause);
    let updated = h.wait_for_menu_items("five suggestions drawn", |items| {
        items.len() >= 5 && items[0].label == "alpha" && items[1].label == "beta"
    });
    let beta_bounds = h
        .view
        .debug_bounds(row_selector(updated[1].index))
        .expect("beta row bounds after update");
    assert!(
        beta_bounds.contains(&ignore_pt),
        "release point {ignore_pt:?} should now sit over 'beta' ({beta_bounds:?})"
    );

    // Release at the exact same spot: no replacement may occur; Ignore or nothing happens.
    h.view
        .simulate_mouse_up(ignore_pt, MouseButton::Left, Modifiers::default());
    h.draw();

    assert_eq!(
        h.read(|e| e.text().to_owned()),
        "speling",
        "releasing a press started on Ignore must never replace 'speling' with a suggestion"
    );
    assert!(
        snapshot_files(&h.data_dir).is_empty(),
        "must not write learned words to disk"
    );
    if h.is_menu_open() {
        assert_eq!(
            wavy_underlines(&mut h.view).len(),
            1,
            "when mouse-up does nothing, the misspelling remains underlined"
        );
        h.close_menu();
    } else {
        wait_until_visual(
            &mut h.view,
            "Ignore accepted word when menu closed on release",
            |view| wavy_underlines(view).is_empty(),
        );
    }
    no_system_dictionary_call(&backend);
}

#[gpui::test]
fn language_round_trip_en_vi_en_while_menu_open_invalidates_all_spelling_actions(
    cx: &mut TestAppContext,
) {
    for action in ["alpha", "Ignore", "Learn in this app"] {
        let mut app = cx.new_app();
        let backend = five_suggestion_backend();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
        let errors: Rc<RefCell<Vec<SpellcheckError>>> = Rc::default();
        let recorded = errors.clone();
        h.view.update(|_, cx| {
            set_spellcheck_error_handler(cx, move |error, _, _| {
                recorded.borrow_mut().push(error);
            });
        });

        let input = h.entity.clone();
        let focus = h.editor_focus();
        h.focus_editor();
        wait_for_input_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("speling", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "initial en-US underline", |view| {
            wavy_underlines(view).len() == 1
        });

        // Open a loaded English spelling menu and keep it open across en -> vi -> en.
        let pt = input_word_point(&mut h.view, &input, "editor-host", "speling");
        h.right_click(pt);
        h.wait_for_menu_items("en-US suggestions loaded", |items| {
            items.first().is_some_and(|row| row.label == "alpha")
        });

        h.update(|e, _, cx| e.set_spellcheck(language("vi-VN"), cx));
        wait_for_input_ready(&mut h, "vi-VN");
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "vi-VN underline", |view| {
            wavy_underlines(view).len() == 1
        });

        h.update(|e, _, cx| e.set_spellcheck(language("en-US"), cx));
        wait_for_input_ready(&mut h, "en-US");
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "returned en-US underline", |view| {
            wavy_underlines(view).len() == 1
        });

        h.assert_menu_open();
        h.click_menu_item(action);
        h.assert_menu_closed();
        settle_visual(&mut h.view);

        assert_eq!(
            h.read(|e| e.text().to_owned()),
            "speling",
            "stale {action:?} after en-US -> vi-VN -> en-US must not modify the text"
        );
        assert_eq!(
            wavy_underlines(&mut h.view).len(),
            1,
            "stale {action:?} after en-US -> vi-VN -> en-US must keep the misspelling underlined"
        );
        assert!(
            snapshot_files(&h.data_dir).is_empty(),
            "stale {action:?} after en-US -> vi-VN -> en-US must write nothing to disk"
        );
        assert!(
            errors.borrow().is_empty(),
            "stale {action:?} after en-US -> vi-VN -> en-US must not report a storage error: {:?}",
            errors.borrow()
        );
        assert_eq!(h.focused(), Some(focus));
        no_system_dictionary_call(&backend);
    }
}

#[gpui::test]
fn end_while_loading_with_nine_extension_rows_stays_visible_after_update_and_enter_runs_it(
    cx: &mut TestAppContext,
) {
    let backend = five_suggestion_backend();
    let activated: Rc<RefCell<Vec<usize>>> = Rc::default();
    let record = activated.clone();
    let mut h = MenuHarness::open(cx, backend.clone(), move |window, cx| {
        TextInput::new(window, cx)
            .spellcheck(language("en-US"))
            .extend_context_menu(move |mut menu, _, _| {
                for index in 1..=9 {
                    let record = record.clone();
                    menu = menu.entry(format!("Extension {index}"), move |_, _| {
                        record.borrow_mut().push(index);
                    });
                }
                menu
            })
    });
    assert_eq!(
        h.view.update(|window, _| window.viewport_size()),
        size(px(640.), px(480.)),
        "test requires a 640x480 window"
    );

    let input = h.entity.clone();
    let editor_focus = h.editor_focus();
    h.focus_editor();
    wait_for_input_ready(&mut h, "en-US");

    h.update(|e, _, cx| e.set_text("speling", cx));
    advance_for_check(&mut h.view);
    wait_until_visual(&mut h.view, "speling underline", |view| {
        wavy_underlines(view).len() == 1
    });

    let mid = word_middle_utf16("speling", "speling");
    set_input_selection(&mut h.view, &input, mid..mid);
    h.draw();

    let pause = backend.pause_worker();
    h.open_via_keyboard();
    h.key("end");
    assert_eq!(
        selected_menu_label(&mut h.view).as_deref(),
        Some("Extension 9")
    );

    let loading_items = h.menu_items();
    let last_before = loading_items
        .iter()
        .find(|row| row.label == "Extension 9")
        .expect("Extension 9 while loading");
    let menu_bounds_before = h
        .view
        .debug_bounds("menu-surface")
        .expect("menu-surface before update");
    let row_bounds_before = h
        .view
        .debug_bounds(row_selector(last_before.index))
        .expect("Extension 9 bounds before update");
    assert!(
        menu_bounds_before.top() <= row_bounds_before.top()
            && row_bounds_before.bottom() <= menu_bounds_before.bottom(),
        "Extension 9 ({row_bounds_before:?}) must be visible inside {menu_bounds_before:?} while loading"
    );
    let menu_focus = h.focused();

    // Let the five suggestions arrive and verify the selected row stays inside visible menu bounds.
    drop(pause);
    let updated = h.wait_for_menu_items("five suggestions loaded", |items| {
        items.first().is_some_and(|row| row.label == "alpha")
            && items.iter().any(|row| row.label == "epsilon")
    });
    assert_eq!(h.focused(), menu_focus);
    assert_eq!(
        selected_menu_label(&mut h.view).as_deref(),
        Some("Extension 9")
    );

    let last_after = updated
        .iter()
        .find(|row| row.label == "Extension 9")
        .expect("Extension 9 after update");
    let menu_bounds_after = h
        .view
        .debug_bounds("menu-surface")
        .expect("menu-surface after update");
    let first_bounds_after = h
        .view
        .debug_bounds(row_selector(updated[0].index))
        .expect("first suggestion row bounds after update");
    assert!(
        first_bounds_after.top() < menu_bounds_after.top(),
        "menu must overflow and scroll in the 640x480 window ({first_bounds_after:?} vs {menu_bounds_after:?})"
    );
    let row_bounds_after = h
        .view
        .debug_bounds(row_selector(last_after.index))
        .expect("Extension 9 bounds after update");
    assert!(
        menu_bounds_after.top() <= row_bounds_after.top()
            && row_bounds_after.bottom() <= menu_bounds_after.bottom(),
        "selected row 'Extension 9' ({row_bounds_after:?}) must stay within visible menu bounds {menu_bounds_after:?} after suggestions arrive"
    );

    h.key("enter");
    h.assert_menu_closed();
    assert_eq!(
        *activated.borrow(),
        vec![9],
        "Enter must invoke the visible selected row ('Extension 9')"
    );
    assert_eq!(h.focused(), Some(editor_focus));
    assert_eq!(h.read(|e| e.text().to_owned()), "speling");
    no_system_dictionary_call(&backend);
}

#[gpui::test]
fn seven_grapheme_limited_text_input_omits_spelling_and_offers_fitting_correction(
    cx: &mut TestAppContext,
) {
    // 1. Over-limit "spelling" (8 graphemes) is omitted; fitting "spelled" (7) and "spell" (5) are offered.
    {
        let mut app = cx.new_app();
        let backend = memory(&["en-US"]);
        backend.misspell("en-US", "speling", &["spelling", "spelled", "spell"]);
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextInput::new(window, cx)
                .max_length(7)
                .spellcheck(language("en-US"))
        });
        let input = h.entity.clone();
        let editor_focus = h.editor_focus();
        h.focus_editor();
        wait_for_input_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("speling", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "speling underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let pt = input_word_point(&mut h.view, &input, "editor-host", "speling");
        h.right_click(pt);
        let items = h.wait_for_menu_items("suggestions loaded for length-limited input", |items| {
            items.iter().any(|row| row.label == "spelled")
        });
        let labels: Vec<&str> = items.iter().map(|row| row.label.as_str()).collect();
        assert!(
            !labels.contains(&"spelling"),
            "7-grapheme-limited TextInput must not offer 8-grapheme 'spelling': {labels:?}"
        );
        let spelled = items
            .iter()
            .find(|row| row.label == "spelled")
            .expect("7-grapheme correction 'spelled' must be offered");
        let spell = items
            .iter()
            .find(|row| row.label == "spell")
            .expect("5-grapheme correction 'spell' must be offered");
        assert!(spelled.enabled, "'spelled' must be enabled");
        assert!(spell.enabled, "'spell' must be enabled");
        assert!(
            spelled.index < spell.index,
            "fitting suggestions must preserve system order: {labels:?}"
        );

        h.click_menu_item("spelled");
        h.assert_menu_closed();
        assert_eq!(h.read(|e| e.text().to_owned()), "spelled");
        assert_eq!(h.focused(), Some(editor_focus));
        no_system_dictionary_call(&backend);
    }

    // 2. When every suggestion exceeds the 7-grapheme limit, none are offered ("No suggestions").
    {
        let mut app = cx.new_app();
        let backend = memory(&["en-US"]);
        backend.misspell("en-US", "speling", &["spelling", "spilling"]);
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextInput::new(window, cx)
                .max_length(7)
                .spellcheck(language("en-US"))
        });
        let input = h.entity.clone();
        h.focus_editor();
        wait_for_input_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("speling", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "speling underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let pt = input_word_point(&mut h.view, &input, "editor-host", "speling");
        h.right_click(pt);
        let items = h.wait_for_menu_items(
            "over-limit suggestions settled for length-limited input",
            |items| {
                items
                    .first()
                    .is_some_and(|row| row.label == "No suggestions" || row.label == "spelling")
            },
        );
        let labels: Vec<&str> = items.iter().map(|row| row.label.as_str()).collect();
        assert!(
            !labels.contains(&"spelling") && !labels.contains(&"spilling"),
            "over-limit suggestions must all be omitted: {labels:?}"
        );
        assert_eq!(
            items[0].label, "No suggestions",
            "omitting all over-limit suggestions must fall back to 'No suggestions': {labels:?}"
        );
        assert!(!items[0].enabled, "'No suggestions' must be disabled");
        h.close_menu();
        no_system_dictionary_call(&backend);
    }
}

#[gpui::test]
fn vietnamese_failed_learn_toast_reads_expected_copy(cx: &mut TestAppContext) {
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", "flurb", &["blur"]);
    let parent = TempDir::new().unwrap();
    let blocker = parent.path().join("blocked-data-dir");
    fs::write(&blocker, b"untouched").unwrap();

    let mut h =
        MenuHarness::open_with_data_dir(cx, backend.clone(), blocker.clone(), |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
    set_app_locale(&mut h.view, "vi");

    let seen: Rc<RefCell<Vec<(SpellcheckError, SharedString)>>> = Rc::default();
    let recorded = seen.clone();
    h.view.update(|_, cx| {
        set_spellcheck_error_handler(cx, move |error, _, cx| {
            let message = yard_i18n::t(cx, "yard_ui.spellcheck_learn_failed");
            recorded.borrow_mut().push((error, message));
        });
    });

    let input = h.entity.clone();
    h.focus_editor();
    wait_for_input_ready(&mut h, "en-US");

    h.update(|e, _, cx| e.set_text("flurb", cx));
    advance_for_check(&mut h.view);
    wait_until_visual(&mut h.view, "flurb underline", |view| {
        wavy_underlines(view).len() == 1
    });

    let pt = input_word_point(&mut h.view, &input, "editor-host", "flurb");
    h.right_click(pt);
    h.wait_for_menu_items("Vietnamese Learn item", |items| {
        items
            .iter()
            .any(|row| row.label == "Thêm vào từ điển của ứng dụng")
    });
    h.click_menu_item("Thêm vào từ điển của ứng dụng");
    h.assert_menu_closed();

    wait_until_visual(&mut h.view, "Vietnamese failed-Learn error", |_| {
        !seen.borrow().is_empty()
    });
    let seen = seen.borrow().clone();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, SpellcheckError::Storage);
    assert_eq!(
        seen[0].1.as_ref(),
        "Không thể thêm từ vào từ điển của ứng dụng.",
        "Vietnamese failed-Learn toast text must match the reviewed wording"
    );
    assert!(
        !seen[0].1.contains("flurb"),
        "failed-Learn toast must never name the word"
    );

    settle_visual(&mut h.view);
    assert_eq!(wavy_underlines(&mut h.view).len(), 1);
    assert_eq!(fs::read(&blocker).unwrap(), b"untouched");
    no_system_dictionary_call(&backend);
}
