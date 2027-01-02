//! Contract tests for `tab-close` and `tab-reopen` lifecycle logging.

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, DismissEvent, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, MouseButton, Pixels, Render, SharedString, Styled,
    TestAppContext, VisualTestContext, Window, WindowHandle, WindowOptions, div, px, size,
};
use serde_json::json;
use std::{cell::RefCell, rc::Rc};
use tracing::Level;
use yard_shell::{
    self as shell, Extension, Page, PropsView, Shell, Titled, bind_default_keys, new_shell,
};
use yard_test::{capture_trace, press_key};

yard_test::install_before_main!();

#[cfg(target_os = "macos")]
const CLOSE_KEY: &str = "cmd-w";
#[cfg(not(target_os = "macos"))]
const CLOSE_KEY: &str = "ctrl-w";

#[cfg(target_os = "macos")]
const REOPEN_KEY: &str = "cmd-shift-t";
#[cfg(not(target_os = "macos"))]
const REOPEN_KEY: &str = "ctrl-shift-t";

const SECRET_TITLE: &str = "PrivateTabTitle999";
const SECRET_PROP: &str = "PrivatePropValue888";

#[derive(Clone, Default, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct SecretProps {
    secret: String,
}

struct SecretCard {
    node: String,
    focus: FocusHandle,
}

impl PropsView<SecretProps> for SecretCard {
    fn set_props(&mut self, _: SecretProps, _: &mut Context<Self>) {}
}

impl Titled for SecretCard {
    fn title(&self, _: &App) -> SharedString {
        SECRET_TITLE.into()
    }
}

impl Render for SecretCard {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .id(SharedString::from(format!("card-{node}")))
            .debug_selector(move || format!("CARD-{node}"))
            .track_focus(&self.focus)
            .size_full()
    }
}

struct TestModal {
    focus: FocusHandle,
}

impl Focusable for TestModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EventEmitter<DismissEvent> for TestModal {}
impl yard_ui::ModalView for TestModal {}

impl Render for TestModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("modal-test")
            .debug_selector(|| "MODAL-TEST".into())
            .track_focus(&self.focus)
            .w(px(200.))
            .h(px(120.))
    }
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    cx.run_until_parked();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let open = cx.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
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
    cx.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    draw(window, cx);
    window
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector}"))
}

#[gpui::test]
fn tab_close_and_reopen_log_groups_fields_nesting_and_refusals_without_private_data(
    cx: &mut TestAppContext,
) {
    capture_trace(|trace| {
        let ext = cx.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            for component in ["tour.card", "tour.required"] {
                ext.register_with_props::<SecretProps, SecretCard>(
                    cx,
                    component,
                    &[],
                    |_, node, _, window, cx| {
                        let focus = shell::focus_handle(window, cx, node.as_str())
                            .unwrap_or_else(|| cx.focus_handle())
                            .tab_index(0)
                            .tab_stop(true);
                        SecretCard {
                            node: node.to_string(),
                            focus,
                        }
                    },
                );
                ext.register_title::<SecretCard>(cx, component);
            }
            ext.require(cx, "tour.required");
            ext.register_page(cx, Page::new("one").title("One"), |_, cx| {
                cx.new(|cx| SecretCard {
                    node: "page".into(),
                    focus: cx.focus_handle(),
                })
                .into()
            });
            ext.place_root(cx, "tabs", "yard.tabs");
            for name in ["alpha", "beta", "gamma"] {
                ext.place_with_props(
                    cx,
                    name,
                    "tour.card",
                    "tabs",
                    "children",
                    json!({ "secret": SECRET_PROP }),
                );
            }
            ext.place(cx, "pinned", "tour.required", "tabs", "children");
            ext
        });
        let window = open_window(cx);
        let mut visual = VisualTestContext::from_window(window.into(), cx);

        // 1. Close via button -> `tab-close{node="alpha", by="tab"}` with `layout-op` inside.
        let g_mark = trace.groups().len();
        let alpha_tab = bounds(&mut visual, "TAB-alpha").center();
        visual.simulate_mouse_move(alpha_tab, None, Default::default());
        draw(window, cx);
        let close_btn = bounds(&mut visual, "CLOSE-alpha").center();
        visual.simulate_click(close_btn, Default::default());
        draw(window, cx);
        let groups = trace.groups();
        let close_group = groups[g_mark..]
            .iter()
            .find(|g| {
                g.name == "tab-close"
                    && g.fields.get("node").map(String::as_str) == Some("alpha")
                    && g.fields.get("by").map(String::as_str) == Some("tab")
            })
            .unwrap_or_else(|| panic!("missing tab-close tab group: {:?}", &groups[g_mark..]));
        assert!(
            groups[g_mark..]
                .iter()
                .any(|g| g.name == "layout-op" && g.parent == Some(close_group.id)),
            "layout-op must be nested inside tab-close: {:?}",
            &groups[g_mark..]
        );
        assert!(
            trace
                .lines_in(close_group)
                .iter()
                .any(|l| l.level == Level::DEBUG && l.message.contains("tab close")),
            "existing `tab close` debug line must appear inside tab-close"
        );

        // 2. Close via middle click -> `tab-close{node="beta", by="tab"}`.
        let g_mark = trace.groups().len();
        let beta_tab = bounds(&mut visual, "TAB-beta").center();
        visual.simulate_mouse_down(beta_tab, MouseButton::Middle, Default::default());
        visual.simulate_mouse_up(beta_tab, MouseButton::Middle, Default::default());
        draw(window, cx);
        assert!(
            trace.groups()[g_mark..].iter().any(|g| {
                g.name == "tab-close"
                    && g.fields.get("node").map(String::as_str) == Some("beta")
                    && g.fields.get("by").map(String::as_str) == Some("tab")
            }),
            "missing tab-close tab group"
        );

        // 3. Close via key -> `tab-close{node="gamma", by="key"}`.
        let gamma_card = bounds(&mut visual, "CARD-gamma").center();
        visual.simulate_click(gamma_card, Default::default());
        draw(window, cx);
        let g_mark = trace.groups().len();
        press_key(&mut visual, CLOSE_KEY);
        draw(window, cx);
        assert!(
            trace.groups()[g_mark..].iter().any(|g| {
                g.name == "tab-close"
                    && g.fields.get("node").map(String::as_str) == Some("gamma")
                    && g.fields.get("by").map(String::as_str) == Some("key")
            }),
            "missing tab-close key group"
        );

        // 4. Reopen opens `tab-reopen`.
        let g_mark = trace.groups().len();
        press_key(&mut visual, REOPEN_KEY);
        draw(window, cx);
        assert!(
            trace.groups()[g_mark..]
                .iter()
                .any(|g| g.name == "tab-reopen"),
            "missing tab-reopen group: {:?}",
            &trace.groups()[g_mark..]
        );

        // 5. Refusal on required tab via key logs INFO (no WARN/ERROR).
        let pinned_tab = bounds(&mut visual, "TAB-pinned").center();
        visual.simulate_click(pinned_tab, Default::default());
        draw(window, cx);
        let pinned_card = bounds(&mut visual, "CARD-pinned").center();
        visual.simulate_click(pinned_card, Default::default());
        draw(window, cx);
        let l_mark = trace.lines().len();
        press_key(&mut visual, CLOSE_KEY);
        draw(window, cx);
        assert!(
            trace.lines()[l_mark..]
                .iter()
                .any(|l| l.level == Level::INFO),
            "refusing required tab close must log INFO"
        );

        // 6. Reopen refusal when id is already in use logs INFO and drops entry.
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                ext.add(window, cx, "beta", "tour.card", "tabs", "children");
            })
            .unwrap();
        draw(window, cx);
        let l_mark = trace.lines().len();
        press_key(&mut visual, REOPEN_KEY);
        draw(window, cx);
        assert!(
            trace.lines()[l_mark..]
                .iter()
                .any(|l| l.level == Level::INFO),
            "dropping conflicting reopen entry must log INFO"
        );

        // 7. Reopen refused while page or modal is open logs INFO.
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| ext.open_page(window, cx, "one"))
            .unwrap();
        draw(window, cx);
        let l_mark = trace.lines().len();
        press_key(&mut visual, REOPEN_KEY);
        draw(window, cx);
        assert!(
            trace.lines()[l_mark..]
                .iter()
                .any(|l| l.level == Level::INFO)
        );
        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| ext.close_page(window, cx, "one"))
            .unwrap();
        draw(window, cx);

        AnyWindowHandle::from(window)
            .update(cx, |_, window, cx| {
                ext.toggle_modal::<TestModal>(window, cx, |_, cx| TestModal {
                    focus: cx.focus_handle().tab_index(0).tab_stop(true),
                });
            })
            .unwrap();
        draw(window, cx);
        let l_mark = trace.lines().len();
        press_key(&mut visual, REOPEN_KEY);
        draw(window, cx);
        assert!(
            trace.lines()[l_mark..]
                .iter()
                .any(|l| l.level == Level::INFO)
        );

        // 8. No title, no props value, no WARN, no ERROR anywhere.
        let all_groups = format!("{:?}", trace.groups());
        let all_lines = format!("{:?}", trace.lines());
        assert!(!all_groups.contains(SECRET_TITLE) && !all_lines.contains(SECRET_TITLE));
        assert!(!all_groups.contains(SECRET_PROP) && !all_lines.contains(SECRET_PROP));
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
        trace.assert_no_errors();
    });
}
