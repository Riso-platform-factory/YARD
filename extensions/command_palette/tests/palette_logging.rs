use gpui::{Action, AppContext, InteractiveElement, IntoElement, Styled, TestAppContext};
use yard_log_capture::{TraceGroup, TraceLine};
use yard_shell::Extension;

yard_log_capture::install_before_main!();

/// The palette's key, per the contract: `cmd-shift-p` on macOS and
/// `ctrl-shift-p` elsewhere.
#[cfg(target_os = "macos")]
const TOGGLE_KEY: &str = "cmd-shift-p";
#[cfg(not(target_os = "macos"))]
const TOGGLE_KEY: &str = "ctrl-shift-p";

// The test card's own actions, so `command-run` has something to dispatch.
gpui::actions!(palette_test, [Banquet, Bequest, Quest, Quiet]);

/// The target of the card handlers' own lines, so they land inside the
/// `command-run` group.
const PROBE: &str = "palette_logging_probe";

/// A query no log line may hold. It has capitals, accents and `_`,
/// so the text as typed, its lowercase, and its folded form all differ. Its
/// words, `banquet` and `test`, find `palette test: banquet` alone, a command
/// this test never runs, so no line names it for another reason.
const PRIVATE_QUERY: &str = "BÀNQUÉT_tést";

struct Card {
    node: String,
}

impl gpui::Render for Card {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let mut card = gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full();
        // The element handling the card's actions tracks the node's own
        // handle: they are available only while this card has the focus.
        if let Some(handle) = yard_shell::focus_handle(window, cx, &self.node) {
            card = card
                .track_focus(&handle)
                .key_context("palette_test")
                .on_action(|_: &Banquet, _, _| tracing::info!(target: PROBE, "banquet ran"))
                .on_action(|_: &Bequest, _, _| tracing::info!(target: PROBE, "bequest ran"))
                .on_action(|_: &Quest, _, _| tracing::info!(target: PROBE, "quest ran"))
                .on_action(|_: &Quiet, _, _| tracing::info!(target: PROBE, "quiet ran"));
        }
        card
    }
}

fn draw(window: gpui::WindowHandle<yard_shell::Shell>, cx: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

/// Clicks the center of the element with `selector`.
fn click(visual: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has bounds"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
}

fn val(value: &str) -> &str {
    value.trim_matches('"')
}

fn ancestor_names(groups: &[TraceGroup], group_id: Option<u64>) -> Vec<&str> {
    let mut names = Vec::new();
    let mut current = group_id;
    while let Some(id) = current {
        let Some(g) = groups.iter().find(|g| g.id == id) else {
            break;
        };
        names.push(g.name.as_str());
        current = g.parent;
    }
    names.reverse();
    names
}

fn line_field<'a>(line: &'a TraceLine, key: &str) -> Option<&'a str> {
    line.fields.get(key).map(|v| val(v))
}

/// The commands the palette must list for the current focus: every available
/// action once, without `NoAction`, `Unbind`, or hidden actions.
fn expected_commands(visual: &mut gpui::VisualTestContext) -> Vec<String> {
    visual.update(|window, cx| {
        let mut names: Vec<String> = window
            .available_actions(cx)
            .iter()
            .map(|action| action.name().to_string())
            .collect();
        names.retain(|name| {
            let name = name.as_str();
            !yard_ui::is_action_hidden(cx, name)
                && name != command_palette::Toggle::name_for_type()
                && !name.ends_with("::NoAction")
                && !name.ends_with("::Unbind")
        });
        names.sort();
        names.dedup();
        names
    })
}

#[gpui::test]
fn listing_matching_and_running_commands_log_what_the_contract_tables(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            // The startup binds the default keys in `app-init`, before extensions run.
            let _group = tracing::info_span!("app-init").entered();
            yard_shell::bind_default_keys(cx);
            yard_ui::bind_text_input_keys(cx);
        });
        cx.update(|cx| {
            // The startup wraps each extension's setup in `extension-init`.
            let _group =
                tracing::info_span!("extension-init", extension = "command_palette").entered();
            let ext = Extension::new(cx, "command_palette").unwrap();
            command_palette::init(cx, &ext);
        });
        cx.update(|cx| {
            let test = Extension::new(cx, "palette_test").unwrap();
            test.register(cx, "palette_test.card", &[], |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                })
                .into()
            });
            test.place_root(cx, "root", "yard.row");
            for node in ["a", "b"] {
                test.place(cx, node, "palette_test.card", "root", "children");
            }
        });
        let window = {
            let __yard_open = cx
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
        cx.simulate_window_resize(window.into(), gpui::size(gpui::px(800.), gpui::px(600.)));
        draw(window, cx);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        click(&mut visual, "CARD-a");
        draw(window, cx);
        visual.simulate_keystrokes(TOGGLE_KEY);
        draw(window, cx);
        // `items matched` follows the keystrokes: `q`, `e`, `q`, `backspace`.
        visual.simulate_input("q");
        visual.simulate_input("e");
        visual.simulate_input("q");
        visual.simulate_keystrokes("backspace");
        // The query is back to `qe`: `enter` runs the first match, `quest`.
        visual.simulate_keystrokes("enter");
        draw(window, cx);
        visual.run_until_parked();
        // Back on the card, these are the commands the palette listed.
        let expected = expected_commands(&mut visual);
        // The private query is typed into a second palette, then dismissed.
        let typed_from = trace.lines().len();
        visual.simulate_keystrokes(TOGGLE_KEY);
        draw(window, cx);
        // Type one character at a time so each keystroke completes its search
        // and logs deterministically; dropped searches are tested in yard_ui.
        for ch in PRIVATE_QUERY.chars() {
            visual.simulate_input(&ch.to_string());
        }
        draw(window, cx);
        visual.simulate_keystrokes("escape");
        draw(window, cx);
        visual.run_until_parked();

        let groups = trace.groups();
        let all_lines = trace.lines();
        let all_records = trace.records();
        // The lines before the private query was typed, and the lines from then on.
        let (lines, typed_lines) = all_lines.split_at(typed_from);
        for name in [
            "palette_test::Banquet",
            "palette_test::Bequest",
            "palette_test::Quest",
            "palette_test::Quiet",
            "yard::FocusDown",
            "yard::FocusLeft",
            "yard::FocusRight",
            "yard::FocusUp",
            "yard::Hide",
            "yard::SelectNextTab",
            "yard::SelectPreviousTab",
            "yard::ToggleZoom",
        ] {
            assert!(
                expected.iter().any(|candidate| candidate == name),
                "{name} is available where the focus is"
            );
        }
        // The key is bound: inside the extension's `keys-bind` group, inside its
        // `extension-init`, one DEBUG line names the key, the action, and `Shell`.
        assert!(
            lines.iter().any(|line| {
                let chain = ancestor_names(&groups, line.group);
                let in_palette_ext = line
                    .group
                    .and_then(|id| groups.iter().find(|g| g.id == id))
                    .and_then(|g| g.parent)
                    .and_then(|pid| groups.iter().find(|g| g.id == pid))
                    .is_some_and(|pg| {
                        pg.name == "extension-init"
                            && pg.fields.get("extension").map(|v| val(v)) == Some("command_palette")
                    });
                chain.ends_with(&["extension-init", "keys-bind"])
                    && in_palette_ext
                    && line.level == tracing::Level::DEBUG
                    && line_field(line, "keys") == Some(TOGGLE_KEY)
                    && line_field(line, "action") == Some("command_palette::Toggle")
                    && line_field(line, "context") == Some("Shell")
            }),
            "one `bound` line for `{TOGGLE_KEY}`/`command_palette::Toggle`/`Shell` inside the extension's `keys-bind` in {lines:#?}"
        );
        // `commands listed` at DEBUG with `count`, inside the modal layer's
        // `modal-show` group.
        let modal_show = groups
            .iter()
            .find(|g| g.name == "modal-show" && g.level == tracing::Level::INFO)
            .expect("the palette opens inside a `modal-show` group");
        assert!(modal_show.entered, "`modal-show` must be entered");
        assert_eq!(
            lines
                .iter()
                .filter(|line| {
                    line.group == Some(modal_show.id)
                        && line.level == tracing::Level::DEBUG
                        && line.message.contains("commands listed")
                        && line_field(line, "count") == Some(expected.len().to_string().as_str())
                })
                .count(),
            1,
            "one `commands listed` at DEBUG with `count={}` inside `{modal_show:?}` in {lines:#?}",
            expected.len()
        );
        // `items matched` at TRACE with `query_length` and `count`, one per
        // keystroke: `q` matches the four `qe` commands, `e` keeps them, a third
        // `q` empties the list, and `backspace` brings them back.
        let matched: Vec<&TraceLine> = lines
            .iter()
            .filter(|line| {
                line.target.starts_with("yard_ui")
                    && line.level == tracing::Level::TRACE
                    && line.message.contains("items matched")
            })
            .collect();
        assert_eq!(
            matched.len(),
            4,
            "one `items matched` line per keystroke in {lines:#?}"
        );
        for (line, (query_length, count)) in matched.iter().zip([(1, 4), (2, 4), (3, 0), (2, 4)]) {
            assert!(
                line_field(line, "query_length") == Some(query_length.to_string().as_str())
                    && line_field(line, "count") == Some(count.to_string().as_str()),
                "`items matched` with query_length={query_length} and count={count}: {line:?}"
            );
        }
        // A `command-run{action}` group wraps the dispatch: the action's own line
        // is inside it.
        let command_run = {
            let found: Vec<&TraceGroup> = groups
                .iter()
                .filter(|g| {
                    g.name == "command-run"
                        && g.level == tracing::Level::INFO
                        && g.fields.get("action").map(|v| val(v)) == Some("palette_test::Quest")
                })
                .collect();
            assert_eq!(
                found.len(),
                1,
                "one `command-run` group for `palette_test::Quest` in {groups:#?}"
            );
            assert!(found[0].entered, "`command-run` must be entered");
            found[0]
        };
        assert!(
            lines.iter().any(|line| {
                line.group == Some(command_run.id)
                    && line.level == tracing::Level::INFO
                    && line.message == "quest ran"
            }),
            "the action's own `quest ran` line is inside `{command_run:?}` in {lines:#?}"
        );
        let yard_errors: Vec<_> = all_lines
            .iter()
            .filter(|line| line.level == tracing::Level::ERROR)
            .collect();
        let diag_errors: Vec<_> = all_records
            .iter()
            .filter(|r| {
                (r.target.starts_with("yard") || r.target.starts_with("command_palette"))
                    && r.level == log::Level::Error
            })
            .collect();
        assert!(
            yard_errors.is_empty() && diag_errors.is_empty(),
            "nothing at ERROR: trace={yard_errors:#?} diag={diag_errors:#?}"
        );
        // The private query is matched with its accents, case and `_`
        // folded, one `items matched` line per keystroke, and the last one
        // counts the one command it finds.
        let typed_matched: Vec<&TraceLine> = typed_lines
            .iter()
            .filter(|line| {
                line.target.starts_with("yard_ui")
                    && line.level == tracing::Level::TRACE
                    && line.message.contains("items matched")
            })
            .collect();
        assert_eq!(
            typed_matched.len(),
            PRIVATE_QUERY.chars().count(),
            "one `items matched` line per keystroke of the private query in {typed_lines:#?}"
        );
        let last = typed_matched.last().expect("a last `items matched`");
        assert!(
            line_field(last, "query_length") == Some(PRIVATE_QUERY.len().to_string().as_str())
                && line_field(last, "count") == Some("1"),
            "the whole private query finds `palette test: banquet` alone: {last:?}"
        );
        // The query text is never logged: not as typed, not in lowercase, and not
        // folded, whole or word by word. Lengths and counts are all a line holds.
        let folded = yard_i18n::search_key(PRIVATE_QUERY);
        assert_eq!(folded, "banquet_test");
        let lower_query = PRIVATE_QUERY.to_lowercase();
        let folded_words = folded.replace('_', " ");
        let forbidden = [
            PRIVATE_QUERY,
            lower_query.as_str(),
            "BÀNQUÉT",
            "bànquét",
            "tést",
            folded.as_str(),
            folded_words.as_str(),
            "banquet",
        ];
        trace.assert_absent(&forbidden, "the query text is logged");
        assert!(
            typed_lines
                .iter()
                .all(|line| !matches!(line.level, tracing::Level::ERROR | tracing::Level::WARN)),
            "nothing at ERROR or WARN while the private query is typed in {typed_lines:#?}"
        );
    });
}
