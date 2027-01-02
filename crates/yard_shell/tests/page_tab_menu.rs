//! Contract tests for the context menu on title-bar page tabs and its absence
//! on tabs inside a page's own status bar zone.

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, InteractiveElement, IntoElement,
    MouseButton, Pixels, Render, Role, Styled, TestAppContext, VisualTestContext, Window,
    WindowHandle, WindowOptions, div, px, size,
};
use std::{cell::RefCell, rc::Rc};
use yard_shell::{
    Bars, Extension, Page, PageBars, PageClose, Shell, Tab, Tabs, bind_default_keys,
    configure_bars, new_shell, open_pages,
};
use yard_test::press_key;
use yard_ui::Menu;

struct Pane {
    selector: &'static str,
}

impl Render for Pane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let selector = self.selector;
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .size_full()
    }
}

fn selector(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    cx.run_until_parked();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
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
    cx.simulate_window_resize(window.into(), size(px(1200.), px(700.)));
    draw(window, cx);
    window
}

fn bounds(visual: &mut VisualTestContext, sel: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(sel)
        .unwrap_or_else(|| panic!("missing debug bounds for {sel}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MenuRow {
    role: Role,
    label: String,
    disabled: bool,
    shortcut: Option<String>,
}

fn open_menu_rows(visual: &mut VisualTestContext) -> Vec<MenuRow> {
    let (_, _, rows) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("context menu must be open");
    rows.into_iter()
        .map(|(_, node)| MenuRow {
            role: node.role(),
            label: node.label().unwrap_or_default().to_owned(),
            disabled: node.is_disabled(),
            shortcut: node.keyboard_shortcut().map(str::to_owned),
        })
        .collect()
}

fn assert_page_menu_shape(rows: &[MenuRow]) {
    let shape: Vec<(Role, &str)> = rows
        .iter()
        .map(|row| (row.role, row.label.as_str()))
        .collect();
    assert_eq!(
        shape,
        [
            (Role::MenuItem, "Close Tab"),
            (Role::MenuItem, "Close Others"),
            (Role::Splitter, ""),
            (Role::MenuItem, "Close Left"),
            (Role::MenuItem, "Close Right"),
            (Role::Splitter, ""),
            (Role::MenuItem, "Close All"),
        ]
    );
}

fn right_click(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    sel: &'static str,
) {
    let center = bounds(visual, sel).center();
    visual.simulate_mouse_move(center, None, Default::default());
    visual.simulate_mouse_down(center, MouseButton::Right, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Right, Default::default());
    draw(window, cx);
}

fn click_menu_entry(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    label: &str,
) {
    let rows = open_menu_rows(visual);
    let index = rows
        .iter()
        .position(|row| row.role == Role::MenuItem && row.label == label)
        .unwrap_or_else(|| panic!("menu entry {label:?} missing from {rows:?}"));
    assert!(
        !rows[index].disabled,
        "menu entry {label:?} must be enabled: {rows:?}"
    );
    let row_bounds = bounds(visual, selector(format!("menu-row-{index}")));
    visual.simulate_click(row_bounds.center(), Default::default());
    draw(window, cx);
}

fn live_close_tab_shortcut(visual: &mut VisualTestContext) -> String {
    visual.update(|window, cx| {
        let action = cx
            .build_action("yard::CloseTab", None)
            .expect("yard::CloseTab must be registered");
        let binding = window
            .highest_precedence_binding_for_action(action.as_ref())
            .expect("yard::CloseTab must have a key binding");
        let os = cx.platform_info().os;
        binding
            .keystrokes()
            .iter()
            .map(|key| key.display(os).to_string())
            .collect::<Vec<_>>()
            .join(" ")
    })
}

type CloseLog = Rc<RefCell<Vec<(String, PageClose)>>>;

fn setup_five_pages(cx: &mut TestAppContext) -> (Extension, CloseLog, WindowHandle<Shell>) {
    let log = CloseLog::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        configure_bars(cx, Bars::default());
        yard_shell::set_window_title(cx, "Workspace");
        let ext = Extension::new(cx, "pages").unwrap();
        ext.register(cx, "pages.root", &[], |_, _, _, cx| {
            cx.new(|_| Pane { selector: "root" }).into()
        });
        ext.place_root(cx, "root", "pages.root");
        for (id, title, sel) in [
            ("p1", "Page One", "page-p1"),
            ("p2", "Page Two", "page-p2"),
            ("p3", "Page Three", "page-p3"),
            ("p4", "Page Four", "page-p4"),
            ("p5", "Page Five", "page-p5"),
        ] {
            let log = log.clone();
            ext.register_page(
                cx,
                Page::new(id).title(title).on_close(move |reason, _, _| {
                    log.borrow_mut().push((id.into(), reason));
                }),
                move |_, cx| cx.new(|_| Pane { selector: sel }).into(),
            );
        }
        ext
    });
    let window = open_window(cx);
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            for id in ["p1", "p2", "p3", "p4", "p5"] {
                ext.open_page(window, cx, id);
            }
        })
        .unwrap();
    draw(window, cx);
    (ext, log, window)
}

#[gpui::test]
fn page_tab_menu_has_same_rows_without_selecting_and_shows_live_shortcut(cx: &mut TestAppContext) {
    let (_ext, _log, window) = setup_five_pages(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(visual.debug_bounds("page-p5").is_some());

    let expected_shortcut = live_close_tab_shortcut(&mut visual);
    right_click(window, cx, &mut visual, "page-tab:p3");
    let rows = open_menu_rows(&mut visual);
    assert_page_menu_shape(&rows);
    assert_eq!(
        rows[0].shortcut.as_deref(),
        Some(expected_shortcut.as_str())
    );
    assert!(
        visual.debug_bounds("page-p5").is_some(),
        "right-clicking an unselected page tab must not select it"
    );

    press_key(&mut visual, "escape");
    draw(window, cx);
    assert!(visual.update(|window, cx| Menu::a11y_nodes(window, cx).is_none()));
}

#[gpui::test]
fn page_tab_menu_closes_others_left_right_and_all_in_order_with_tab_reason(
    cx: &mut TestAppContext,
) {
    struct Case {
        entry: &'static str,
        remaining: &'static [&'static str],
        closed: &'static [&'static str],
        shown: &'static str,
    }

    let cases = [
        Case {
            entry: "Close Others",
            remaining: &["p3"],
            closed: &["p1", "p2", "p4", "p5"],
            shown: "page-p3",
        },
        Case {
            entry: "Close Left",
            remaining: &["p3", "p4", "p5"],
            closed: &["p1", "p2"],
            shown: "page-p3",
        },
        Case {
            entry: "Close Right",
            remaining: &["p1", "p2", "p3"],
            closed: &["p4", "p5"],
            shown: "page-p3",
        },
        Case {
            entry: "Close All",
            remaining: &[],
            closed: &["p1", "p2", "p3", "p4", "p5"],
            shown: "root",
        },
    ];

    for case in cases {
        let mut app = cx.new_app();
        let (_ext, log, window) = setup_five_pages(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        let p3_tab = bounds(&mut visual, "page-tab:p3").center();
        visual.simulate_click(p3_tab, Default::default());
        draw(window, &mut app);
        assert!(visual.debug_bounds("page-p3").is_some());

        right_click(window, &mut app, &mut visual, "page-tab:p3");
        click_menu_entry(window, &mut app, &mut visual, case.entry);

        assert_eq!(
            visual.update(|window, cx| open_pages(window, cx)),
            case.remaining,
            "{}: remaining pages",
            case.entry
        );
        let expected_log: Vec<(String, PageClose)> = case
            .closed
            .iter()
            .map(|id| ((*id).to_owned(), PageClose::Tab))
            .collect();
        assert_eq!(
            *log.borrow(),
            expected_log,
            "{}: on_close must run once per closed page, left to right, with PageClose::Tab",
            case.entry
        );
        assert!(
            visual.debug_bounds(case.shown).is_some(),
            "{}: expected {} to be shown",
            case.entry,
            case.shown
        );
        if case.remaining.is_empty() {
            assert!(visual.debug_bounds("page-tabs").is_none());
            assert!(visual.debug_bounds("window-title").is_some());
        }
    }
}

#[gpui::test]
fn page_already_closed_by_earlier_on_close_is_skipped(cx: &mut TestAppContext) {
    let log = CloseLog::default();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        configure_bars(cx, Bars::default());
        let ext = Extension::new(cx, "pages").unwrap();
        ext.register(cx, "pages.root", &[], |_, _, _, cx| {
            cx.new(|_| Pane { selector: "root" }).into()
        });
        ext.place_root(cx, "root", "pages.root");

        let owner = ext.clone();
        let log_first = log.clone();
        ext.register_page(
            cx,
            Page::new("p1").title("One").on_close(
                move |reason, window: &mut Window, cx: &mut App| {
                    log_first.borrow_mut().push(("p1".into(), reason));
                    owner.close_page(window, cx, "p2");
                },
            ),
            |_, cx| {
                cx.new(|_| Pane {
                    selector: "page-p1",
                })
                .into()
            },
        );
        for (id, title, sel) in [
            ("p2", "Two", "page-p2"),
            ("p3", "Three", "page-p3"),
            ("p4", "Four", "page-p4"),
        ] {
            let log = log.clone();
            ext.register_page(
                cx,
                Page::new(id).title(title).on_close(move |reason, _, _| {
                    log.borrow_mut().push((id.into(), reason));
                }),
                move |_, cx| cx.new(|_| Pane { selector: sel }).into(),
            );
        }
        ext
    });
    let window = open_window(cx);
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            for id in ["p1", "p2", "p3", "p4"] {
                ext.open_page(window, cx, id);
            }
        })
        .unwrap();
    draw(window, cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    right_click(window, cx, &mut visual, "page-tab:p1");
    click_menu_entry(window, cx, &mut visual, "Close All");

    assert!(
        visual
            .update(|window, cx| open_pages(window, cx))
            .is_empty()
    );
    assert_eq!(
        *log.borrow(),
        [
            ("p1".into(), PageClose::Tab),
            ("p2".into(), PageClose::Tab),
            ("p3".into(), PageClose::Tab),
            ("p4".into(), PageClose::Tab),
        ],
        "p2 closed by p1's on_close must be skipped so its callback runs only once"
    );
}

#[gpui::test]
fn tabs_in_page_status_zone_open_no_menu(cx: &mut TestAppContext) {
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        bind_default_keys(cx);
        configure_bars(cx, Bars::default());
        let ext = Extension::new(cx, "pages").unwrap();
        ext.register(cx, "pages.root", &[], |_, _, _, cx| {
            cx.new(|_| Pane { selector: "root" }).into()
        });
        ext.place_root(cx, "root", "pages.root");
        ext.register_page(cx, Page::new("host").title("Host"), |_, cx| {
            cx.new(|_| Pane { selector: "host" }).into()
        });
        ext
    });
    let window = open_window(cx);
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            ext.open_page(window, cx, "host");
            ext.set_page_bars(
                window,
                cx,
                "host",
                PageBars::new().status_bar(
                    Tabs::new([
                        Tab::new("s1", "First").closable(),
                        Tab::new("s2", "Second").closable(),
                    ])
                    .selected("s1"),
                ),
            );
        })
        .unwrap();
    draw(window, cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    assert!(visual.debug_bounds("yard-tab-s1").is_some());
    right_click(window, cx, &mut visual, "yard-tab-s1");
    assert!(
        visual.update(|window, cx| Menu::a11y_nodes(window, cx).is_none()),
        "tabs in a page's own status zone must not open a menu"
    );
    assert!(visual.debug_bounds("menu-surface").is_none());
}
