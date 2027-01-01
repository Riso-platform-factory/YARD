yard_log_capture::install_before_main!();

use gpui::{
    AppContext, ClipboardItem, Entity, Focusable, ParentElement, Styled, TestAppContext, div, px,
};
use yard_ui::{TextInput, bind_text_input_keys, v_flex};

struct Host {
    input: Entity<TextInput>,
}

impl gpui::Render for Host {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex()
            .size_full()
            .child(div().w(px(240.)).child(self.input.clone()))
    }
}

// The number of key bindings the contract's table gives for this OS.
#[cfg(target_os = "macos")]
const BINDINGS: usize = 41;
#[cfg(not(target_os = "macos"))]
const BINDINGS: usize = 28;

#[cfg(target_os = "macos")]
const KEYS: &[&str] = &[
    "shift-backspace",
    "backspace",
    "ctrl-h",
    "delete",
    "ctrl-d",
    "alt-backspace",
    "alt-delete",
    "cmd-backspace",
    "cmd-delete",
    "ctrl-k",
    "left",
    "right",
    "ctrl-b",
    "ctrl-f",
    "alt-left",
    "alt-right",
    "cmd-left",
    "cmd-right",
    "home",
    "end",
    "ctrl-a",
    "ctrl-e",
    "shift-left",
    "shift-right",
    "ctrl-shift-b",
    "ctrl-shift-f",
    "alt-shift-left",
    "alt-shift-right",
    "cmd-shift-left",
    "cmd-shift-right",
    "shift-home",
    "shift-end",
    "ctrl-shift-a",
    "ctrl-shift-e",
    "cmd-a",
    "cmd-c",
    "cmd-x",
    "cmd-v",
    "cmd-z",
    "cmd-shift-z",
    "enter",
];

#[cfg(not(target_os = "macos"))]
const KEYS: &[&str] = &[
    "shift-backspace",
    "backspace",
    "delete",
    "ctrl-backspace",
    "ctrl-delete",
    "left",
    "right",
    "ctrl-left",
    "ctrl-right",
    "home",
    "end",
    "shift-left",
    "shift-right",
    "ctrl-shift-left",
    "ctrl-shift-right",
    "shift-home",
    "shift-end",
    "ctrl-a",
    "ctrl-insert",
    "shift-delete",
    "shift-insert",
    "ctrl-c",
    "ctrl-x",
    "ctrl-v",
    "ctrl-z",
    "ctrl-shift-z",
    "ctrl-y",
    "enter",
];

#[cfg(target_os = "macos")]
const CLIPBOARD_KEYS: (&str, &str, &str, &str) = ("cmd-a", "cmd-c", "cmd-x", "cmd-v");
#[cfg(not(target_os = "macos"))]
const CLIPBOARD_KEYS: (&str, &str, &str, &str) = ("ctrl-a", "ctrl-c", "ctrl-x", "ctrl-v");

#[gpui::test]
fn the_input_logs_its_bindings_each_change_the_confirm_and_the_clipboard(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (host, cx) = cx.add_window_view(|window, cx| Host {
        input: cx.new(|cx| TextInput::new(window, cx)),
    });
    let input = host.read_with(cx, |host, _| host.input.clone());
    cx.update(|window, cx| input.focus_handle(cx).focus(window, cx));

    // The keys are bound inside `app-init`: one group carrying the count, with
    // one debug line per binding.
    yard_log_capture::capture_trace(|trace| {
        let app_init = tracing::info_span!("app-init");
        let _entered = app_init.entered();
        cx.update(|_, cx| bind_text_input_keys(cx));
        drop(_entered);

        let app_init_group = trace.group("app-init").expect("app-init group");
        let group = trace
            .group("text-input-keys")
            .expect("binding the keys opens the text-input-keys group");
        assert_eq!(
            group.fields.get("count").map(String::as_str),
            Some(BINDINGS.to_string().as_str()),
            "the group carries the number of bindings: {group:?}"
        );
        assert_eq!(
            group.parent,
            Some(app_init_group.id),
            "the group is inside app-init: {group:?}"
        );
        let inside = trace.lines_in(&group);
        assert_eq!(
            inside.len(),
            BINDINGS,
            "one debug line per binding inside the group: {inside:?}"
        );
        assert!(
            inside
                .iter()
                .all(|line| line.level == tracing::Level::DEBUG),
            "each binding line is a debug line: {inside:?}"
        );
        for key in KEYS {
            assert!(
                inside.iter().any(|line| {
                    line.message.contains(key)
                        || line.fields.values().any(|value| value.contains(key))
                }),
                "a binding line names {key}: {inside:?}"
            );
        }
    });

    // Each change logs `text changed` at trace with the text's length; moves
    // log none.
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_input("hi");
        let changed: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.level == tracing::Level::TRACE && line.message.contains("text changed")
            })
            .collect();
        assert_eq!(
            changed.len(),
            2,
            "one 'text changed' per typed character: {changed:?}"
        );
        assert_eq!(
            changed[0].fields.get("length").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            changed[1].fields.get("length").map(String::as_str),
            Some("2")
        );
    });

    yard_log_capture::capture_trace(|trace| {
        cx.simulate_keystrokes("left right backspace");
        let changed: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.level == tracing::Level::TRACE && line.message.contains("text changed")
            })
            .collect();
        assert_eq!(
            changed.len(),
            1,
            "the moves log nothing; the backspace changes once: {changed:?}"
        );
        assert_eq!(
            changed[0].fields.get("length").map(String::as_str),
            Some("1")
        );
    });

    // Enter logs `text confirmed` at debug with the text's length.
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_keystrokes("enter");
        let lines = trace.lines();
        let confirmed: Vec<_> = lines
            .iter()
            .filter(|line| {
                line.level == tracing::Level::DEBUG && line.message.contains("text confirmed")
            })
            .collect();
        assert_eq!(
            confirmed.len(),
            1,
            "enter logs 'text confirmed' once: {lines:?}"
        );
        assert_eq!(
            confirmed[0].fields.get("length").map(String::as_str),
            Some("1")
        );
    });

    // Copy, cut, and paste each log at debug with the length. The clipboard is
    // seeded after the cut so the paste has a length of its own.
    yard_log_capture::capture_trace(|trace| {
        let (all, copy, cut, paste) = CLIPBOARD_KEYS;
        cx.simulate_keystrokes(all);
        cx.simulate_keystrokes(copy);
        cx.simulate_keystrokes(cut);
        cx.write_to_clipboard(ClipboardItem::new_string("pq".into()));
        cx.simulate_keystrokes(paste);

        let all_lines = trace.lines();
        for (message, length) in [("copied", "1"), ("cut", "1"), ("pasted", "2")] {
            let lines: Vec<_> = all_lines
                .iter()
                .filter(|line| {
                    line.level == tracing::Level::DEBUG && line.message.contains(message)
                })
                .collect();
            assert_eq!(lines.len(), 1, "one '{message}' debug line: {all_lines:?}");
            assert_eq!(
                lines[0].fields.get("length").map(String::as_str),
                Some(length),
                "{lines:?}"
            );
        }
    });
}
