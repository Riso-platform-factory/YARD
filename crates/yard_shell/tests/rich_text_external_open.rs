#![cfg(feature = "dev")]

// Integration tests for RichText links wired to yard_shell's checked external-open.
// Lives alongside crates/yard_shell/tests/external_open.rs because yard_shell depends
// on yard_ui and owns external-open.

use gpui::{
    AnyElement, Bounds, Context, FocusHandle, InteractiveElement, IntoElement, KeyBinding,
    KeyUpEvent, Keystroke, Modifiers, ParentElement, Pixels, Render, Styled, TestAppContext,
    VisualTestContext, Window,
    accesskit::{Action, Role},
    div, px, size,
};
use std::{cell::RefCell, rc::Rc};
use yard_ui::{RichText, v_flex};

gpui::actions!(rich_text_shell_tests, [NextStop, PreviousStop]);

struct Host<F> {
    content: F,
    before: FocusHandle,
    after: FocusHandle,
}

impl<F: Fn(&mut Window, &mut gpui::App) -> AnyElement + 'static> Render for Host<F> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .items_start()
            .gap_3()
            .p_4()
            .key_context("RichTextShellHost")
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .child(
                div()
                    .id("shell-before")
                    .track_focus(&self.before)
                    .h(px(20.)),
            )
            .child(div().w(px(520.)).child((self.content)(window, cx)))
            .child(div().id("shell-after").track_focus(&self.after).h(px(20.)))
    }
}

struct ShellFixture {
    visual: VisualTestContext,
    before: FocusHandle,
}

impl ShellFixture {
    fn open(
        cx: &mut TestAppContext,
        shell_first: bool,
        content: impl Fn(&mut Window, &mut gpui::App) -> AnyElement + 'static,
    ) -> Self {
        cx.update(|cx| {
            // yard_app::startup initializes yard_shell::init before yard_ui::init.
            // Both orders must leave yard_shell's checked link opener installed.
            if shell_first {
                yard_shell::init(cx);
                yard_ui::init(cx);
            } else {
                yard_ui::init(cx);
                yard_shell::init(cx);
            }
            cx.bind_keys([
                KeyBinding::new("tab", NextStop, Some("RichTextShellHost")),
                KeyBinding::new("shift-tab", PreviousStop, Some("RichTextShellHost")),
            ]);
        });
        let window = cx.open_window(size(px(600.), px(400.)), |_, cx| Host {
            content,
            before: cx.focus_handle().tab_stop(true),
            after: cx.focus_handle().tab_stop(true),
        });
        let before = window.read_with(cx, |host, _| host.before.clone()).unwrap();
        let mut fixture = Self {
            visual: VisualTestContext::from_window(window.into(), cx),
            before,
        };
        fixture.visual.update(|window, cx| {
            window.activate_window();
            window.focus(&fixture.before, cx);
        });
        fixture.draw();
        fixture
    }

    fn draw(&mut self) {
        self.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.visual.run_until_parked();
    }

    fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("expected debug selector `{selector}`"))
    }

    fn click(&mut self, selector: &'static str) {
        let center = self.bounds(selector).center();
        self.visual.simulate_click(center, Modifiers::default());
        self.draw();
    }

    fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .expect("valid keystroke")
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(KeyUpEvent { keystroke });
        self.draw();
    }
}

#[gpui::test]
fn clicking_allowed_links_opens_via_checked_open_url_and_refused_urls_do_not_open(
    cx: &mut TestAppContext,
) {
    for shell_first in [true, false] {
        let mut app = cx.new_app();
        let mut fixture = ShellFixture::open(&mut app, shell_first, |_, _| {
            v_flex()
                .gap_2()
                .child(
                    RichText::new()
                        .id("refused-links")
                        .link("JS", "javascript:alert(1)")
                        .text(" ")
                        .link("File", "file:///etc/hosts")
                        .text(" ")
                        .link("Creds", "https://user:pass@example.com/secret")
                        .text(" ")
                        .link("Data", "data:text/html,hi"),
                )
                .child(
                    RichText::new()
                        .id("allowed-links")
                        .link("Guide", "HTTPS://Example.COM/guide?x=1")
                        .text(" ")
                        .link("Mail", "mailto:yard-test@example.com?subject=YARD"),
                )
                .into_any_element()
        });

        assert_eq!(fixture.visual.cx.opened_url(), None);

        for (idx, selector) in [
            "refused-links/link/0",
            "refused-links/link/1",
            "refused-links/link/2",
            "refused-links/link/3",
        ]
        .into_iter()
        .enumerate()
        {
            fixture.click(selector);
            assert_eq!(
                fixture.visual.cx.opened_url(),
                None,
                "shell_first={shell_first}: refused link {idx} must not reach GPUI open_url"
            );
        }

        fixture.click("allowed-links/link/0");
        assert_eq!(
            fixture.visual.cx.opened_url().as_deref(),
            Some("https://example.com/guide?x=1"),
            "shell_first={shell_first}: allowed https link must reach GPUI as its url serialization"
        );

        fixture.click("allowed-links/link/1");
        assert_eq!(
            fixture.visual.cx.opened_url().as_deref(),
            Some("mailto:yard-test@example.com?subject=YARD"),
            "shell_first={shell_first}: allowed mailto link must open through checked open_url"
        );

        // Clicking a refused link after an allowed one must not overwrite opened_url.
        fixture.click("refused-links/link/0");
        assert_eq!(
            fixture.visual.cx.opened_url().as_deref(),
            Some("mailto:yard-test@example.com?subject=YARD")
        );
    }
}

#[gpui::test]
fn on_link_replaces_default_checked_opener_and_keyboard_and_a11y_use_checked_opener(
    cx: &mut TestAppContext,
) {
    let custom = Rc::new(RefCell::new(Vec::<String>::new()));
    let custom_cb = custom.clone();

    let mut fixture = ShellFixture::open(cx, true, move |_, _| {
        let custom = custom_cb.clone();
        v_flex()
            .gap_2()
            .child(
                RichText::new()
                    .id("custom-override")
                    .link("Custom", "https://example.com/custom-only")
                    .on_link(move |url, _, _| custom.borrow_mut().push(url.to_owned())),
            )
            .child(
                RichText::new()
                    .id("kbd-checked")
                    .link("Safe", "https://example.com/from-keyboard")
                    .text(" ")
                    .link("Unsafe", "javascript:alert(2)"),
            )
            .child(
                RichText::new()
                    .id("a11y-checked")
                    .link("Bad", "file:///etc/passwd")
                    .text(" ")
                    .link("Good", "https://example.com/from-a11y"),
            )
            .into_any_element()
    });

    // .on_link replaces the default opener even when yard_shell is initialized.
    fixture.click("custom-override/link/0");
    assert_eq!(&*custom.borrow(), &["https://example.com/custom-only"]);
    assert_eq!(
        fixture.visual.cx.opened_url(),
        None,
        ".on_link must replace the shell's default opener"
    );

    // Tab through custom-override/link/0 -> kbd-checked/link/0 ("Safe") -> Enter.
    fixture.visual.update(|window, cx| {
        window.focus(&fixture.before, cx);
    });
    fixture.draw();
    fixture.key("tab"); // custom-override/link/0
    fixture.key("tab"); // kbd-checked/link/0
    fixture.key("enter");
    assert_eq!(
        fixture.visual.cx.opened_url().as_deref(),
        Some("https://example.com/from-keyboard")
    );

    // Tab to kbd-checked/link/1 ("Unsafe") -> Enter must be refused.
    fixture.key("tab");
    fixture.key("enter");
    assert_eq!(
        fixture.visual.cx.opened_url().as_deref(),
        Some("https://example.com/from-keyboard"),
        "refused URL activated via keyboard must not reach GPUI"
    );

    // Accessibility Action::Click through the rendered tree goes through the checked opener too.
    let good_id = fixture.visual.update(|window, cx| {
        let tree = RichText::rendered_a11y_tree("a11y-checked", window, cx)
            .expect("rendered RichText with id exposes an accessibility tree");
        let bad_id = tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Link && node.label() == Some("Bad"))
            .expect("rendered Bad link node")
            .0;
        let good_id = tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Link && node.label() == Some("Good"))
            .expect("rendered Good link node")
            .0;
        assert!(RichText::dispatch_a11y_action(
            "a11y-checked",
            bad_id,
            Action::Click,
            window,
            cx,
        ));
        good_id
    });
    assert_eq!(
        fixture.visual.cx.opened_url().as_deref(),
        Some("https://example.com/from-keyboard")
    );
    fixture.visual.update(|window, cx| {
        assert!(RichText::dispatch_a11y_action(
            "a11y-checked",
            good_id,
            Action::Click,
            window,
            cx,
        ));
    });
    assert_eq!(
        fixture.visual.cx.opened_url().as_deref(),
        Some("https://example.com/from-a11y")
    );
}
