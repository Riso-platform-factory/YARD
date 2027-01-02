#[path = "support/contracts.rs"]
mod support;

use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, ParentElement, Render, Styled, TestAppContext, Window, div, px,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Mutex,
};
use support::Fixture;
use yard_shell::{Extension, Page};
use yard_ui::{Modal, ModalHideReason, ModalView, Section, TextInput, v_flex};

yard_test::install_before_main!();

// Every test takes this lock so non-capturing tests cannot prime tracing
// callsites before the capturing test runs.
static TRACE_LOCK: Mutex<()> = Mutex::new(());

#[cfg(target_os = "macos")]
const OPEN_KEY: &str = "cmd-,";
#[cfg(not(target_os = "macos"))]
const OPEN_KEY: &str = "ctrl-,";

#[cfg(target_os = "macos")]
const CLOSE_KEY: &str = "cmd-w";
#[cfg(not(target_os = "macos"))]
const CLOSE_KEY: &str = "ctrl-w";

const SETTINGS_PAGE: &str = "settings_editor.settings";
const OTHER_PAGE: &str = "other_page.other";

struct BlankPage;

impl Render for BlankPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

struct DraftModal {
    focus: FocusHandle,
    input: Entity<TextInput>,
    allow_dismiss: Rc<Cell<bool>>,
    asked: Rc<RefCell<Vec<ModalHideReason>>>,
    hidden: Rc<Cell<usize>>,
}

impl DraftModal {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        allow_dismiss: Rc<Cell<bool>>,
        asked: Rc<RefCell<Vec<ModalHideReason>>>,
        hidden: Rc<Cell<usize>>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(window, cx).label("Draft"));
        Self {
            focus: cx.focus_handle(),
            input,
            allow_dismiss,
            asked,
            hidden,
        }
    }
}

impl EventEmitter<DismissEvent> for DraftModal {}

impl Focusable for DraftModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for DraftModal {
    fn on_before_dismiss(
        &mut self,
        reason: ModalHideReason,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> bool {
        self.asked.borrow_mut().push(reason);
        self.allow_dismiss.get()
    }

    fn on_hide(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.hidden.set(self.hidden.get() + 1);
    }
}

impl Render for DraftModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Modal::new("draft-modal")
            .aria_label("Draft modal")
            .track_focus(&self.focus)
            .section(
                Section::new().child(
                    v_flex()
                        .p_4()
                        .child(div().w(px(220.)).child(self.input.clone())),
                ),
            )
    }
}

struct ModalHandle {
    input: Entity<TextInput>,
    asked: Rc<RefCell<Vec<ModalHideReason>>>,
    hidden: Rc<Cell<usize>>,
}

fn open_draft_modal(f: &mut Fixture, allow: bool) -> ModalHandle {
    let allow_dismiss = Rc::new(Cell::new(allow));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let hidden = Rc::new(Cell::new(0usize));
    let input_slot = Rc::new(RefCell::new(None));

    let ext = f.ext.clone();
    let allow_b = allow_dismiss.clone();
    let asked_b = asked.clone();
    let hidden_b = hidden.clone();
    let slot_b = input_slot.clone();

    f.visual.update(|window, cx| {
        ext.toggle_modal::<DraftModal>(window, cx, move |window, cx| {
            let modal = DraftModal::new(window, cx, allow_b, asked_b, hidden_b);
            *slot_b.borrow_mut() = Some(modal.input.clone());
            modal
        });
    });
    f.draw();

    let input = input_slot.borrow_mut().take().expect("draft modal built");
    f.visual.update(|window, cx| {
        input.read(cx).focus_handle(cx).focus(window, cx);
    });
    f.draw();

    ModalHandle {
        input,
        asked,
        hidden,
    }
}

fn register_other_page(cx: &mut gpui::App) -> Extension {
    let ext = Extension::new(cx, "other_page").unwrap();
    ext.register_page(cx, Page::new(OTHER_PAGE).title("Other"), |_, cx| {
        cx.new(|_| BlankPage).into()
    });
    ext
}

fn focus_previous(f: &mut Fixture) {
    let previous = f.previous.clone();
    f.visual.update(|window, cx| {
        window.activate_window();
        window.focus(&previous, cx);
    });
    f.draw();
    assert!(f.visual.update(|window, _| f.previous.is_focused(window)));
}

#[gpui::test]
fn settings_key_closes_an_agreeing_modal_and_moves_typing_to_search(cx: &mut TestAppContext) {
    let _lock = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = Fixture::new(cx, "{}");
    focus_previous(&mut f);

    let modal = open_draft_modal(&mut f, true);
    f.visual.simulate_input("ab");
    f.draw();
    assert_eq!(
        f.visual.read(|cx| modal.input.read(cx).text().to_owned()),
        "ab"
    );

    f.visual.simulate_keystrokes(OPEN_KEY);
    f.draw();

    assert!(
        !f.visual
            .update(|window, cx| yard_shell::has_modal(window, cx)),
        "Settings key must close the open modal"
    );
    assert_eq!(modal.hidden.get(), 1, "the modal's on_hide runs once");
    assert_eq!(
        modal.asked.borrow().as_slice(),
        &[ModalHideReason::Replaced],
        "the modal is asked once with reason Replaced"
    );
    assert_eq!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx)),
        vec![SETTINGS_PAGE]
    );
    assert!(
        f.visual
            .update(|window, cx| yard_shell::page_is_visible(window, cx, SETTINGS_PAGE))
    );

    f.visual.simulate_input("xy");
    f.draw();

    assert_eq!(
        f.visual.read(|cx| modal.input.read(cx).text().to_owned()),
        "ab",
        "the closed modal must not receive further typing"
    );
    let tree = f.tree();
    let search_id = support::control_id(&tree, "Search settings", gpui::Role::TextInput);
    assert_eq!(tree.focus, search_id);
    let search = &tree
        .nodes
        .iter()
        .find(|(id, _)| *id == search_id)
        .unwrap()
        .1;
    assert_eq!(
        search.value(),
        Some("xy"),
        "typing after opening Settings goes to its search field"
    );
    support::assert_native_focus(&mut f, "settings-search");
}

#[gpui::test]
fn closing_settings_opened_over_a_modal_restores_focus_from_before_the_modal(
    cx: &mut TestAppContext,
) {
    let _lock = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = Fixture::new(cx, "{}");
    focus_previous(&mut f);

    let modal = open_draft_modal(&mut f, true);
    f.visual.simulate_input("ab");
    f.draw();

    f.visual.simulate_keystrokes(OPEN_KEY);
    f.draw();

    assert!(
        !f.visual
            .update(|window, cx| yard_shell::has_modal(window, cx)),
        "Settings key must close the open modal"
    );
    assert_eq!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx)),
        vec![SETTINGS_PAGE]
    );
    assert_eq!(modal.hidden.get(), 1);

    f.visual.simulate_keystrokes(CLOSE_KEY);
    f.draw();

    assert!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .is_empty()
    );
    assert!(
        f.visual.update(|window, _| f.previous.is_focused(window)),
        "closing Settings must return focus to the control focused before the modal opened"
    );
}

#[gpui::test]
fn settings_key_keeps_a_refusing_modal_open_and_typing_stays_in_its_field(cx: &mut TestAppContext) {
    let _lock = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = Fixture::new(cx, "{}");
    focus_previous(&mut f);

    let modal = open_draft_modal(&mut f, false);
    f.visual.simulate_input("ab");
    f.draw();

    f.visual.simulate_keystrokes(OPEN_KEY);
    f.draw();

    assert_eq!(
        modal.asked.borrow().as_slice(),
        &[ModalHideReason::Replaced],
        "the modal is asked once with reason Replaced"
    );
    assert!(
        f.visual
            .update(|window, cx| yard_shell::has_modal(window, cx)),
        "a refusing modal stays open"
    );
    assert_eq!(modal.hidden.get(), 0, "a refusing modal must not hide");
    assert!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx))
            .is_empty(),
        "Settings must not open when the modal refuses"
    );

    f.visual.simulate_input("xy");
    f.draw();

    assert_eq!(
        f.visual.read(|cx| modal.input.read(cx).text().to_owned()),
        "abxy",
        "typing continues going to the refusing modal's field"
    );
    assert!(
        f.visual
            .update(|window, cx| modal.input.read(cx).focus_handle(cx).is_focused(window)),
        "focus remains in the refusing modal's field"
    );
}

#[gpui::test]
fn settings_key_refused_by_a_modal_keeps_the_selected_page_unchanged(cx: &mut TestAppContext) {
    let _lock = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let other_ext = Rc::new(RefCell::new(None));
    let other_slot = other_ext.clone();
    let mut f = Fixture::with(cx, "{}", move |cx| {
        *other_slot.borrow_mut() = Some(register_other_page(cx));
    });
    let other_ext = other_ext.borrow_mut().take().expect("other_page extension");
    focus_previous(&mut f);

    f.visual.simulate_keystrokes(OPEN_KEY);
    f.draw();
    assert!(
        f.visual
            .update(|window, cx| yard_shell::page_is_visible(window, cx, SETTINGS_PAGE))
    );

    f.visual.update(|window, cx| {
        other_ext.open_page(window, cx, OTHER_PAGE);
    });
    f.draw();
    assert!(
        f.visual
            .update(|window, cx| yard_shell::page_is_visible(window, cx, OTHER_PAGE))
    );

    let modal = open_draft_modal(&mut f, false);
    f.visual.simulate_input("ab");
    f.draw();

    f.visual.simulate_keystrokes(OPEN_KEY);
    f.draw();

    assert_eq!(
        modal.asked.borrow().as_slice(),
        &[ModalHideReason::Replaced],
        "the modal is asked once with reason Replaced"
    );
    assert!(
        f.visual
            .update(|window, cx| yard_shell::has_modal(window, cx)),
        "a refusing modal stays open"
    );
    assert_eq!(modal.hidden.get(), 0, "a refusing modal must not hide");
    assert_eq!(
        f.visual
            .update(|window, cx| yard_shell::open_pages(window, cx)),
        vec![SETTINGS_PAGE, OTHER_PAGE]
    );
    assert!(
        f.visual
            .update(|window, cx| yard_shell::page_is_visible(window, cx, OTHER_PAGE)),
        "the previously selected page must remain selected"
    );
    assert!(
        !f.visual
            .update(|window, cx| yard_shell::page_is_visible(window, cx, SETTINGS_PAGE)),
        "Settings must not come to the front when the modal refuses"
    );

    f.visual.simulate_input("xy");
    f.draw();
    assert_eq!(
        f.visual.read(|cx| modal.input.read(cx).text().to_owned()),
        "abxy"
    );
}

#[gpui::test]
fn settings_key_logs_modal_kept_open_on_refusal_and_modal_hide_replaced_on_close(
    cx: &mut TestAppContext,
) {
    let _lock = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = Fixture::new(cx, "{}");
    focus_previous(&mut f);

    // Refusing modal: logs "modal kept open" with reason "replaced" and opens no modal-hide group.
    let _refusing = open_draft_modal(&mut f, false);
    yard_test::capture_trace(|trace| {
        f.visual.simulate_keystrokes(OPEN_KEY);
        f.draw();

        let hide_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|g| g.name == "modal-hide")
            .collect();
        assert!(
            hide_groups.is_empty(),
            "refusing modal must not open a modal-hide group: {hide_groups:#?}"
        );
        let kept: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.level == tracing::Level::INFO && line.message.contains("modal kept open")
            })
            .collect();
        assert_eq!(
            kept.len(),
            1,
            "refusal must log one INFO line 'modal kept open': {:#?}",
            trace.lines()
        );
        assert_eq!(
            kept[0].fields.get("reason").map(String::as_str),
            Some("replaced"),
            "refusal line must record reason=replaced: {:#?}",
            kept[0]
        );
        assert_eq!(
            kept[0].fields.get("modal").map(String::as_str),
            Some("DraftModal"),
            "refusal line must name the modal: {:#?}",
            kept[0]
        );
        assert_eq!(
            trace
                .lines()
                .iter()
                .filter(|line| line.level == tracing::Level::ERROR)
                .count(),
            0,
            "refusal must log nothing at ERROR"
        );
    });

    // Clear the refusing modal before opening one that agrees.
    let ext = f.ext.clone();
    f.visual.update(|window, cx| {
        ext.hide_modal(window, cx);
    });
    f.draw();

    // Agreeing modal: logs an entered modal-hide group with reason "replaced".
    let _agreeing = open_draft_modal(&mut f, true);
    yard_test::capture_trace(|trace| {
        f.visual.simulate_keystrokes(OPEN_KEY);
        f.draw();

        let hide_groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|g| g.name == "modal-hide")
            .collect();
        assert_eq!(
            hide_groups.len(),
            1,
            "closing modal must open one modal-hide group: {hide_groups:#?}"
        );
        assert!(hide_groups[0].entered, "modal-hide group must be entered");
        assert_eq!(
            hide_groups[0].fields.get("reason").map(String::as_str),
            Some("replaced"),
            "modal-hide group must record reason=replaced: {:#?}",
            hide_groups[0]
        );
        assert_eq!(
            hide_groups[0].fields.get("modal").map(String::as_str),
            Some("DraftModal"),
            "modal-hide group must name the modal: {:#?}",
            hide_groups[0]
        );
        assert_eq!(
            trace
                .lines()
                .iter()
                .filter(|line| line.level == tracing::Level::ERROR)
                .count(),
            0,
            "closing modal must log nothing at ERROR"
        );
    });
}
