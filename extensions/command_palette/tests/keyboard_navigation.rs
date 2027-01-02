use gpui::{
    App, AppContext, Global, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, TestAppContext,
};
use yard_shell::Extension;
use yard_test::{TestApp, press_key};
use yard_ui::{Button, Toolbar, v_flex};

#[cfg(target_os = "macos")]
const TOGGLE_KEY: &str = "cmd-shift-p";
#[cfg(not(target_os = "macos"))]
const TOGGLE_KEY: &str = "ctrl-shift-p";

gpui::actions!(palette_nav_test, [Quest, Quiet]);

#[derive(Default)]
struct ProbeState {
    runs: Vec<&'static str>,
    bg_clicks: usize,
}

impl Global for ProbeState {}

struct ProbeCard {
    node: String,
}

impl gpui::Render for ProbeCard {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let mut card = v_flex()
            .id("probe-card")
            .role(Role::Group)
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
            .p_2()
            .child(Button::new("bg-btn", "Background").on_click(|_, cx| {
                cx.default_global::<ProbeState>().bg_clicks += 1;
            }));
        if let Some(handle) = yard_shell::focus_handle(window, cx, &self.node) {
            card = card
                .track_focus(&handle)
                .key_context("palette_nav_test")
                .on_action(|_: &Quest, _, cx| {
                    cx.default_global::<ProbeState>().runs.push("quest");
                })
                .on_action(|_: &Quiet, _, cx| {
                    cx.default_global::<ProbeState>().runs.push("quiet");
                });
        }
        card
    }
}

fn probe_extension(cx: &mut App, ext: &Extension) {
    cx.default_global::<ProbeState>();
    ext.register(cx, "palette_nav_test.card", &[], |node, _, _, cx| {
        cx.new(|_| ProbeCard {
            node: node.to_string(),
        })
        .into()
    });
    ext.place_root(cx, "root", "yard.row");
    ext.place(cx, "a", "palette_nav_test.card", "root", "children");
}

#[gpui::test]
fn tab_and_shift_tab_keep_focus_in_the_query_and_insert_no_tab(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("palette_nav_test", probe_extension)
        .boot(cx);
    let mut visual = app.visual(cx);

    // Focus card `a` so its actions are listed when the palette opens.
    let card_bounds = visual.debug_bounds("CARD-a").expect("CARD-a bounds");
    visual.simulate_click(card_bounds.center(), gpui::Modifiers::default());
    app.draw(cx);

    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(cx);
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "command palette opened"
    );

    let query_focus = visual.update(|window, cx| {
        window
            .focused(cx)
            .expect("palette query input receives focus on open")
    });

    // Type part of a query, then press Tab and Shift+Tab: focus stays in the query
    // and no tab character is inserted into the input.
    visual.simulate_input("q");
    app.draw(cx);

    visual.simulate_keystrokes("tab");
    app.draw(cx);
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "Tab must keep the palette open"
    );
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(query_focus.clone()),
        "Tab must keep focus in the palette query"
    );

    visual.simulate_keystrokes("shift-tab");
    app.draw(cx);
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "Shift+Tab must keep the palette open"
    );
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(query_focus),
        "Shift+Tab must keep focus in the palette query"
    );

    // Finish typing `e` (`qe` matches `Quest` and `Quiet`; a stray `\t` would yield 0 matches).
    visual.simulate_input("e");
    app.draw(cx);
    assert!(
        visual.debug_bounds("PICKER-ROW-0").is_some(),
        "query `qe` matches Quest (no tab character was inserted)"
    );
    assert!(
        visual.debug_bounds("PICKER-ROW-1").is_some(),
        "query `qe` matches Quiet"
    );
    assert!(
        visual.debug_bounds("PICKER-ROW-2").is_none(),
        "only Quest and Quiet match `qe`"
    );

    // Up/Down still move the selection and Enter runs the chosen command.
    visual.simulate_keystrokes("down");
    app.draw(cx);
    press_key(&mut visual, "enter");
    app.draw(cx);

    assert!(
        !visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "Enter closes the palette"
    );
    cx.read(|cx| {
        let state = cx.global::<ProbeState>();
        assert_eq!(
            state.runs,
            vec!["quiet"],
            "Down + Enter ran the second matching command"
        );
        assert_eq!(
            state.bg_clicks, 0,
            "background controls were never activated"
        );
    });
}

struct ToolbarProbeCard {
    node: String,
}

impl gpui::Render for ToolbarProbeCard {
    fn render(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let mut card = v_flex()
            .id("toolbar-probe-card")
            .role(Role::Group)
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
            .p_2()
            .child(
                Toolbar::new("window-toolbar")
                    .aria_label("Card actions")
                    .child(Button::new("tb-first", "First").on_click(|_, cx| {
                        cx.default_global::<ProbeState>().bg_clicks += 1;
                    }))
                    .child(Button::new("tb-second", "Second").on_click(|_, cx| {
                        cx.default_global::<ProbeState>().bg_clicks += 1;
                    })),
            );
        if let Some(handle) = yard_shell::focus_handle(window, cx, &self.node) {
            card = card
                .track_focus(&handle)
                .key_context("palette_nav_test")
                .on_action(|_: &Quest, _, cx| {
                    cx.default_global::<ProbeState>().runs.push("quest");
                })
                .on_action(|_: &Quiet, _, cx| {
                    cx.default_global::<ProbeState>().runs.push("quiet");
                });
        }
        card
    }
}

fn toolbar_probe_extension(cx: &mut App, ext: &Extension) {
    cx.default_global::<ProbeState>();
    ext.register(
        cx,
        "palette_nav_test.toolbar_card",
        &[],
        |node, _, _, cx| {
            cx.new(|_| ToolbarProbeCard {
                node: node.to_string(),
            })
            .into()
        },
    );
    ext.place_root(cx, "root", "yard.row");
    ext.place(cx, "a", "palette_nav_test.toolbar_card", "root", "children");
}

#[gpui::test]
fn tab_and_shift_tab_in_palette_unaffected_when_window_has_a_toolbar(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("palette_nav_test", toolbar_probe_extension)
        .boot(cx);
    let mut visual = app.visual(cx);

    // Move focus onto a toolbar member in the window before opening the palette.
    visual.simulate_keystrokes("tab");
    app.draw(cx);
    let toolbar_member_focus = visual.update(|window, cx| {
        window
            .focused(cx)
            .expect("toolbar member focused before opening palette")
    });

    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(cx);
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "command palette opened while window has a Toolbar"
    );

    let query_focus = visual.update(|window, cx| {
        window
            .focused(cx)
            .expect("palette query input receives focus on open")
    });
    assert_ne!(query_focus, toolbar_member_focus);

    // Tab and Shift+Tab inside the palette must stay in the query input and insert no tab,
    // unaffected by the Toolbar present in the window.
    visual.simulate_input("q");
    app.draw(cx);

    visual.simulate_keystrokes("tab");
    app.draw(cx);
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "Tab must keep the palette open when a Toolbar exists in the window"
    );
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(query_focus.clone()),
        "Tab must keep focus in the palette query even when a Toolbar exists in the window"
    );

    visual.simulate_keystrokes("shift-tab");
    app.draw(cx);
    assert!(
        visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "Shift+Tab must keep the palette open when a Toolbar exists in the window"
    );
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(query_focus),
        "Shift+Tab must keep focus in the palette query even when a Toolbar exists in the window"
    );

    // Finish typing `e` and run `Quiet` via Down + Enter.
    visual.simulate_input("e");
    app.draw(cx);
    assert!(
        visual.debug_bounds("PICKER-ROW-0").is_some(),
        "query `qe` matches Quest (no tab character was inserted)"
    );
    assert!(
        visual.debug_bounds("PICKER-ROW-1").is_some(),
        "query `qe` matches Quiet"
    );

    visual.simulate_keystrokes("down");
    app.draw(cx);
    press_key(&mut visual, "enter");
    app.draw(cx);

    assert!(
        !visual.update(|window, cx| yard_shell::has_modal(window, cx)),
        "Enter closes the palette"
    );
    cx.read(|cx| {
        let state = cx.global::<ProbeState>();
        assert_eq!(
            state.runs,
            vec!["quiet"],
            "Down + Enter ran Quiet from the palette"
        );
        assert_eq!(
            state.bg_clicks, 0,
            "background toolbar controls were never activated"
        );
    });
}
