use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, PromptButton, PromptLevel, Render, Styled,
    TestAppContext, VisualTestContext, Window, WindowHandle, div, px, size,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
};
use yard_shell::{Extension, Prompt, Shell};
use yard_ui::{Modal, ModalHideReason, ModalView, Section, TextInput, v_flex};

// Every test takes this lock, including those that do not capture tracing.
static TRACE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, String>,
    entered: Vec<u64>,
    lines: Vec<String>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

#[derive(Default)]
struct Fields(String);
impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        write!(self.0, " {}={value:?}", field.name()).unwrap();
    }
}

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut captured = self.0.lock().unwrap();
        let id = captured.spans.len() as u64 + 1;
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        captured
            .spans
            .insert(id, format!("{}{}", attributes.metadata().name(), fields.0));
        tracing::span::Id::from_u64(id)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = self.0.lock().unwrap();
        let group = captured
            .entered
            .last()
            .map(|id| captured.spans[id].as_str())
            .unwrap_or("none");
        let line = format!("{group}: {}{}", event.metadata().level(), fields.0);
        captured.lines.push(line);
    }
    fn enter(&self, id: &tracing::span::Id) {
        self.0.lock().unwrap().entered.push(id.into_u64());
    }
    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(id.into_u64()));
    }
}

struct Card {
    node: String,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

struct PromptFormModal {
    focus: FocusHandle,
    input: Entity<TextInput>,
    ext: Extension,
    prompts: Rc<Cell<usize>>,
    hidden: Rc<Cell<usize>>,
}

impl PromptFormModal {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        ext: Extension,
        prompts: Rc<Cell<usize>>,
        hidden: Rc<Cell<usize>>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(window, cx).label("Title"));
        Self {
            focus: cx.focus_handle(),
            input,
            ext,
            prompts,
            hidden,
        }
    }
}

impl EventEmitter<DismissEvent> for PromptFormModal {}

impl Focusable for PromptFormModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for PromptFormModal {
    fn on_before_dismiss(
        &mut self,
        _reason: ModalHideReason,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.input.read(cx).text().is_empty() {
            return true;
        }
        self.prompts.set(self.prompts.get() + 1);
        let entity = cx.entity();
        self.ext.prompt(
            Prompt::with_buttons(
                PromptLevel::Warning,
                "Discard changes?",
                vec![PromptButton::new("Discard"), PromptButton::cancel("Cancel")],
            ),
            window,
            cx,
            move |answer, cx| {
                if answer == Some(0) {
                    entity.update(cx, |_, cx| cx.emit(DismissEvent));
                }
            },
        );
        false
    }

    fn on_hide(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.hidden.set(self.hidden.get() + 1);
    }
}

impl Render for PromptFormModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Modal::new("prompt-form")
            .aria_label("Prompt form")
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

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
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
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    draw(window, cx);
    window
}

fn setup_extension(cx: &mut TestAppContext) -> Extension {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_shell::bind_default_keys(cx);
        yard_ui::bind_text_input_keys(cx);
        let ext = Extension::new(cx, "consent").unwrap();
        ext.register(cx, "consent.card", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
            })
            .into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "consent.card", "root", "children");
        ext
    })
}

fn focus_card_a(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let bounds = visual.debug_bounds("CARD-a").expect("CARD-a has bounds");
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
    draw(window, cx);
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::focused_node(window, cx).map(|n| n.to_string()))
            .as_deref(),
        Some("a")
    );
}

fn open_form(
    ext: &Extension,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
) -> (Entity<PromptFormModal>, Rc<Cell<usize>>, Rc<Cell<usize>>) {
    let prompts = Rc::new(Cell::new(0usize));
    let hidden = Rc::new(Cell::new(0usize));
    let slot = Rc::new(RefCell::new(None));
    let ext_b = ext.clone();
    let p_b = prompts.clone();
    let h_b = hidden.clone();
    let s_b = slot.clone();
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.toggle_modal::<PromptFormModal>(window, cx, move |window, cx| {
                let modal = PromptFormModal::new(window, cx, ext_b, p_b, h_b);
                *s_b.borrow_mut() = Some(cx.entity());
                modal
            });
        })
        .unwrap();
    draw(window, cx);
    let entity = slot.borrow_mut().take().expect("form modal built");
    (entity, prompts, hidden)
}

fn dirty_and_focus_input(
    modal: &Entity<PromptFormModal>,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    text: &str,
) -> FocusHandle {
    let focus = gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            let input = modal.read(cx).input.clone();
            input.update(cx, |input, cx| input.set_text(text, cx));
            let focus = input.read(cx).focus_handle(cx);
            focus.focus(window, cx);
            focus
        })
        .unwrap();
    draw(window, cx);
    focus
}

fn has_modal(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> bool {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| yard_shell::has_modal(window, cx))
}

fn focused_node(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> Option<String> {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| yard_shell::focused_node(window, cx).map(|n| n.to_string()))
}

fn focused_handle(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> Option<FocusHandle> {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| window.focused(cx))
}

fn press_escape(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_keystrokes("escape");
    draw(window, cx);
}

fn hide_via_ext(ext: &Extension, window: WindowHandle<Shell>, cx: &mut TestAppContext) -> bool {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| ext.hide_modal(window, cx))
        .unwrap()
}

fn group_of(line: &str) -> &str {
    line.split_once(": ").map(|(group, _)| group).unwrap_or("")
}

#[gpui::test]
fn escape_on_changed_form_prompts_cancel_keeps_focus_and_discard_closes(cx: &mut TestAppContext) {
    let _lock = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let ext = setup_extension(cx);
    let window = open_window(cx);
    focus_card_a(window, cx);

    let (modal, prompts, hidden) = open_form(&ext, window, cx);
    let field_focus = dirty_and_focus_input(&modal, window, cx, "changed");

    // First Escape asks once and keeps the modal open.
    press_escape(window, cx);
    assert_eq!(
        prompts.get(),
        1,
        "Escape on a changed form shows one prompt"
    );
    assert!(cx.has_pending_prompt(), "prompt must be pending");
    assert!(has_modal(window, cx));
    assert_eq!(hidden.get(), 0);

    // Cancel keeps the modal, its text, and focus on the field.
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    draw(window, cx);
    assert!(!cx.has_pending_prompt());
    assert!(has_modal(window, cx));
    assert_eq!(hidden.get(), 0);
    assert_eq!(
        cx.read(|cx| modal.read(cx).input.read(cx).text().to_owned()),
        "changed"
    );
    assert_eq!(
        focused_handle(window, cx),
        Some(field_focus),
        "Cancel must return focus to the field that had it"
    );

    // Second Escape asks again; Discard closes once and restores card focus.
    press_escape(window, cx);
    assert_eq!(prompts.get(), 2);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    draw(window, cx);
    assert!(!cx.has_pending_prompt());
    assert!(!has_modal(window, cx));
    assert_eq!(hidden.get(), 1);
    assert_eq!(
        focused_node(window, cx).as_deref(),
        Some("a"),
        "Discard must restore focus from before the modal"
    );
}

#[gpui::test]
fn hide_modal_through_extension_returns_bool_and_skips_prompt(cx: &mut TestAppContext) {
    let _lock = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let ext = setup_extension(cx);
    let window = open_window(cx);
    focus_card_a(window, cx);

    assert!(
        !hide_via_ext(&ext, window, cx),
        "hide_modal with no modal open must return false"
    );

    let (modal, prompts, hidden) = open_form(&ext, window, cx);
    let _ = dirty_and_focus_input(&modal, window, cx, "dirty");

    assert!(
        hide_via_ext(&ext, window, cx),
        "hide_modal on an open modal must return true"
    );
    draw(window, cx);
    assert_eq!(prompts.get(), 0, "hide_modal must never prompt");
    assert!(!cx.has_pending_prompt());
    assert!(!has_modal(window, cx));
    assert_eq!(hidden.get(), 1);
    assert_eq!(focused_node(window, cx).as_deref(), Some("a"));
}

#[gpui::test]
fn second_windows_modal_is_not_touched(cx: &mut TestAppContext) {
    let _lock = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let ext = setup_extension(cx);
    let w1 = open_window(cx);
    let w2 = open_window(cx);
    focus_card_a(w1, cx);
    focus_card_a(w2, cx);

    let (m1, p1, h1) = open_form(&ext, w1, cx);
    let (m2, p2, h2) = open_form(&ext, w2, cx);
    let _f1 = dirty_and_focus_input(&m1, w1, cx, "win1");
    let f2 = dirty_and_focus_input(&m2, w2, cx, "win2");

    // Discard in window 1 closes only window 1's modal.
    press_escape(w1, cx);
    assert_eq!(p1.get(), 1);
    assert_eq!(p2.get(), 0);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    draw(w1, cx);
    draw(w2, cx);

    assert!(!has_modal(w1, cx));
    assert_eq!(h1.get(), 1);
    assert_eq!(focused_node(w1, cx).as_deref(), Some("a"));

    assert!(has_modal(w2, cx), "second window's modal must stay open");
    assert_eq!(h2.get(), 0);
    assert_eq!(p2.get(), 0);
    assert_eq!(
        cx.read(|cx| m2.read(cx).input.read(cx).text().to_owned()),
        "win2"
    );
    assert_eq!(focused_handle(w2, cx), Some(f2));
}

#[gpui::test]
fn refusal_logs_info_without_modal_hide_group_and_allowed_close_logs_as_today(
    cx: &mut TestAppContext,
) {
    let _lock = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let mut app = cx.new_app();
        let ext = setup_extension(&mut app);
        let window = open_window(&mut app);
        focus_card_a(window, &mut app);

        // Dirty form: Escape is refused and logs "modal kept open".
        let (modal, _prompts, _hidden) = open_form(&ext, window, &mut app);
        let _ = dirty_and_focus_input(&modal, window, &mut app, "unsaved");

        let before_spans = trace.0.lock().unwrap().spans.len();
        let before_lines = trace.0.lock().unwrap().lines.len();
        press_escape(window, &mut app);

        let refusal_spans: Vec<String> = trace
            .0
            .lock()
            .unwrap()
            .spans
            .values()
            .skip(before_spans)
            .map(|span| span.replace('"', ""))
            .collect();
        let refusal_lines: Vec<String> = trace
            .0
            .lock()
            .unwrap()
            .lines
            .iter()
            .skip(before_lines)
            .map(|line| line.replace('"', ""))
            .collect();

        assert!(
            refusal_spans
                .iter()
                .all(|span| !span.starts_with("modal-hide")),
            "refusal must not open a modal-hide group: {refusal_spans:#?}"
        );
        let kept: Vec<&String> = refusal_lines
            .iter()
            .filter(|line| line.contains(": INFO") && line.contains("modal kept open"))
            .collect();
        assert_eq!(
            kept.len(),
            1,
            "refusal must log one INFO line 'modal kept open': {refusal_lines:#?}"
        );
        assert!(
            kept[0].contains("modal=PromptFormModal") && kept[0].contains("reason=escape"),
            "INFO line must include modal and reason: {}",
            kept[0]
        );

        // Answer Discard -> DismissEvent closes the modal and logs modal-hide with focus restored.
        app.simulate_prompt_answer("Discard");
        app.run_until_parked();
        draw(window, &mut app);

        // Clean form: Escape is allowed immediately and logs modal-hide with focus restored.
        let (_clean, _prompts, _hidden) = open_form(&ext, window, &mut app);
        press_escape(window, &mut app);
        assert!(!has_modal(window, &mut app));
    });

    let captured = trace.0.lock().unwrap();
    assert!(captured.entered.is_empty());
    let spans: Vec<String> = captured
        .spans
        .values()
        .map(|span| span.replace('"', ""))
        .collect();
    let lines: Vec<String> = captured
        .lines
        .iter()
        .map(|line| line.replace('"', ""))
        .collect();

    for reason in ["dismiss-event", "escape"] {
        let group = format!("modal-hide modal=PromptFormModal reason={reason}");
        assert_eq!(
            spans.iter().filter(|span| **span == group).count(),
            1,
            "expected one `{group}` group in {spans:#?}"
        );
        assert!(
            lines.iter().any(|line| {
                group_of(line) == group
                    && line.contains(": DEBUG")
                    && line.contains("focus restored")
            }),
            "expected `focus restored` at DEBUG inside `{group}`: {lines:#?}"
        );
    }
    assert_eq!(
        lines.iter().filter(|line| line.contains(": ERROR")).count(),
        0,
        "nothing at ERROR in {lines:#?}"
    );
}
