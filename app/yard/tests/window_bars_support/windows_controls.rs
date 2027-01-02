#[allow(dead_code)]
#[path = "../../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
use super::{both_open, register, root};
use gpui::{
    App, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point,
    Window, point, px,
};
use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
};
use yard_app::{Bar, Click, Item, Meet, Side, SideBar};

gpui::actions!(probe, [CaptionItem]);
use yard_shell::{Extension, Shell, node_bounds, side_bar_state};

thread_local! {
    static ITEM_CLICKS: Cell<usize> = const { Cell::new(0) };
    static RESULT: Cell<Option<std::thread::Result<()>>> = const { Cell::new(None) };
}

#[repr(C)]
struct NativePoint {
    x: i32,
    y: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetActiveWindow() -> isize;
    fn ClientToScreen(window: isize, point: *mut NativePoint) -> i32;
    fn SendMessageTimeoutW(
        window: isize,
        message: u32,
        wparam: usize,
        lparam: isize,
        flags: u32,
        timeout_ms: u32,
        result: *mut usize,
    ) -> isize;
}

fn pack(point: &NativePoint) -> isize {
    ((point.x as u16 as u32) | ((point.y as u16 as u32) << 16)) as isize
}

fn hit_test(window: isize, position: Point<Pixels>, scale: f32) -> isize {
    const WM_MOUSEMOVE: u32 = 0x0200;
    const WM_NCHITTEST: u32 = 0x0084;
    const SMTO_ABORTIFHUNG: u32 = 0x0002;

    let mut point = NativePoint {
        x: (f32::from(position.x) * scale).round() as i32,
        y: (f32::from(position.y) * scale).round() as i32,
    };
    let send = |message, lparam| {
        let mut result = 0;
        // The test owns this HWND and both calls are bounded by a timeout.
        let sent = unsafe {
            SendMessageTimeoutW(
                window,
                message,
                0,
                lparam,
                SMTO_ABORTIFHUNG,
                2000,
                &mut result,
            )
        };
        assert_ne!(sent, 0, "Win32 message {message:#x}");
        result as isize
    };
    // GPUI's WM_NCHITTEST callback uses the current mouse hitboxes.
    send(WM_MOUSEMOVE, pack(&point));
    assert_ne!(unsafe { ClientToScreen(window, &mut point) }, 0);
    send(WM_NCHITTEST, pack(&point))
}

fn probe(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    register(cx, ext, "outline", SideBar::Right, "Outline", 0);
    ext.register_item(
        cx,
        Item::new("caption-client")
            .at(Bar::Title(Side::Right))
            .text("Interactive caption contribution")
            .on_click(Click::action(CaptionItem)),
    );
    ext.on_action(cx, |_: &CaptionItem, _, _| {
        ITEM_CLICKS.set(ITEM_CLICKS.get() + 1)
    });
    cx.observe_new::<Shell>(|_, _, cx| {
        cx.defer(|cx| {
            cx.windows()[0]
                .update(cx, |_, window, _| {
                    window.activate_window();
                    window.on_next_frame(check);
                })
                .expect("native shell window");
        });
    })
    .detach();
}

fn synthetic_click(window: &mut Window, cx: &mut App, client: Point<Pixels>) {
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: client,
            pressed_button: None,
            modifiers: Default::default(),
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            position: client,
            button: MouseButton::Left,
            click_count: 1,
            modifiers: Default::default(),
            first_mouse: false,
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            position: client,
            button: MouseButton::Left,
            click_count: 1,
            modifiers: Default::default(),
        }),
        cx,
    );
}

fn check(window: &mut Window, cx: &mut App) {
    let geometry = catch_unwind(AssertUnwindSafe(|| {
        window.refresh();
        window.draw(cx).clear(cx);
        let title = node_bounds(window, cx, "title_bar").expect("title bar");
        assert!(side_bar_state(window, cx, SideBar::Right).unwrap().open);
        // Sample behind the caption buttons and derived right toggle. Prove
        // the sample actually hits the item via GPUI before querying Win32.
        let [_, caption] = yard_ui::caption_footprint(window, cx);
        let client = point(
            title.right() - caption - window.rem_size() * 4.,
            title.center().y,
        );
        assert!(title.contains(&client));
        let before = ITEM_CLICKS.get();
        synthetic_click(window, cx, client);
        assert_eq!(
            ITEM_CLICKS.get(),
            before + 1,
            "sample reaches the caption item"
        );
        let native_window = unsafe { GetActiveWindow() };
        assert_ne!(native_window, 0, "active native shell window");
        (native_window, window.scale_factor(), title, client)
    }));
    let (native_window, scale, title, client) = match geometry {
        Ok(geometry) => geometry,
        Err(error) => {
            RESULT.set(Some(Err(error)));
            cx.quit();
            return;
        }
    };
    // Send messages off the UI thread so Win32 can dispatch them through GPUI.
    let result = cx.background_executor().spawn(async move {
        catch_unwind(|| {
            let y = title.center().y;
            for (offset, expected) in [(90., 8), (54., 9), (18., 20)] {
                let actual = hit_test(native_window, point(title.right() - px(offset), y), scale);
                assert_eq!(
                    actual, expected,
                    "caption hit test at {offset}px from the edge"
                );
            }
            let content = hit_test(native_window, client, scale);
            assert_eq!(content, 1, "HTCLIENT on the contribution itself");
            let blank = point(title.center().x, y);
            assert_eq!(
                hit_test(native_window, blank, scale),
                2,
                "HTCAPTION on blank title space"
            );
        })
    });
    cx.spawn(async move |cx| {
        RESULT.set(Some(result.await));
        cx.update(|cx| cx.quit());
    })
    .detach();
}

#[test]
#[ignore = "requires a Windows desktop and a fresh test product home"]
fn windows_hit_test_distinguishes_buttons_blank_space_and_title_content() {
    run_probe(
        "Yard Caption Test",
        "test.yard.caption",
        "yard-caption-test",
        probe,
    );
}

fn run_probe(
    name: &'static str,
    identifier: &'static str,
    scheme: &'static str,
    init: yard_app::Init,
) {
    let mut app = yard::startup::application().bars(both_open().title_bar(Meet::Joined));
    app.product.name = name;
    app.product.identifier = identifier;
    app.url_scheme = scheme;
    let variable = app.product.home_variable();
    let home = PathBuf::from(
        std::env::var_os(&variable)
            .unwrap_or_else(|| panic!("set {variable} to a new empty directory")),
    );
    assert!(
        std::fs::read_dir(&home).unwrap().next().is_none(),
        "{variable} must be empty"
    );

    // The shared fixture places an interactive right title contribution.
    // GPUI's Windows quit posts WM_QUIT and returns to libtest.
    yard_app::run(app, &[("probe", init)], |_, _| Vec::new());
    if let Err(error) = RESULT.take().expect("ran the native caption probe") {
        std::panic::resume_unwind(error);
    }
}

#[test]
#[ignore = "requires a Windows desktop and a fresh test product home"]
fn a_native_title_tab_hit_is_client_input() {
    run_probe(
        "Yard Page Caption Test",
        "test.yard.page-caption",
        "yard-page-caption-test",
        |cx, ext| page_probe(cx, ext, true),
    );
}

#[test]
#[ignore = "requires a Windows desktop and a fresh test product home"]
fn title_items_beside_page_tabs_leave_blank_space_as_caption() {
    run_probe(
        "Yard Item Caption Test",
        "test.yard.item-caption",
        "yard-item-caption-test",
        |cx, ext| page_probe(cx, ext, false),
    );
}

fn page_probe(cx: &mut App, ext: &Extension, with_tabs: bool) {
    use gpui::AppContext;
    use yard_app::Page;

    root(cx, ext);
    ext.register_page(cx, Page::new("first").title("First"), |_, cx| {
        cx.new(|_| gpui::Empty).into()
    });
    ext.register_page(cx, Page::new("caption").title("Caption"), |_, cx| {
        cx.new(|_| gpui::Empty).into()
    });
    if !with_tabs {
        ext.register_item(
            cx,
            Item::new("native")
                .at(Bar::Title(Side::Left))
                .text("Interactive item")
                .on_click(Click::action(CaptionItem)),
        );
    }
    ext.on_action(cx, |_: &CaptionItem, _, _| {
        ITEM_CLICKS.set(ITEM_CLICKS.get() + 1)
    });
    let ext = ext.clone();
    cx.observe_new::<Shell>(move |_, _, cx| {
        let ext = ext.clone();
        cx.defer(move |cx| {
            cx.windows()[0]
                .update(cx, |_, window, cx| {
                    window.activate_window();
                    ext.open_page(window, cx, "first");
                    ext.open_page(window, cx, "caption");
                    window.on_next_frame(check_page_control);
                })
                .expect("native shell window");
        });
    })
    .detach();
}

fn check_page_control(window: &mut Window, cx: &mut App) {
    let geometry = catch_unwind(AssertUnwindSafe(|| {
        window.refresh();
        window.draw(cx).clear(cx);
        let title = node_bounds(window, cx, "title_bar").expect("title bar");
        let start = title.left();
        let y = title.center().y;
        let before = ITEM_CLICKS.get();
        let selected = selected_page_title(window, cx);
        // Verify that the sampled point activates the control through GPUI before
        // asking Win32 whether a real click would be sent there.
        let client = (1..=(title.size.width.as_f32() / 24.) as i32)
            .map(|step| point(start + px(step as f32 * 12.), y))
            .find(|&cursor| {
                synthetic_click(window, cx, cursor);
                ITEM_CLICKS.get() > before || selected_page_title(window, cx) != selected
            })
            .expect("a sampled point activates the title control");
        // This fixture has no side items or side bars. Well beyond the short
        // controls and left of the caption buttons is blank in the same title zone.
        let blank = point(start + title.size.width * 0.65, y);
        assert!(blank.x - client.x > px(150.));
        let before_blank = ITEM_CLICKS.get();
        synthetic_click(window, cx, blank);
        assert_eq!(ITEM_CLICKS.get(), before_blank);
        let native_window = unsafe { GetActiveWindow() };
        assert_ne!(native_window, 0, "active native shell window");
        (native_window, window.scale_factor(), client, blank)
    }));
    let (native_window, scale, client, blank) = match geometry {
        Ok(geometry) => geometry,
        Err(error) => {
            RESULT.set(Some(Err(error)));
            cx.quit();
            return;
        }
    };
    let result = cx.background_executor().spawn(async move {
        catch_unwind(|| {
            assert_eq!(
                hit_test(native_window, client, scale),
                1,
                "HTCLIENT over the title control"
            );
            assert_eq!(
                hit_test(native_window, blank, scale),
                2,
                "HTCAPTION over blank space in the claimed zone"
            );
        })
    });
    cx.spawn(async move |cx| {
        RESULT.set(Some(result.await));
        cx.update(|cx| cx.quit());
    })
    .detach();
}

#[test]
#[ignore = "requires a Windows desktop and a fresh test product home"]
fn a_horizontal_wheel_over_a_title_tab_scrolls_the_overflowing_strip() {
    run_probe(
        "Yard Title Tab Wheel Test",
        "test.yard.title-tab-wheel",
        "yard-title-tab-wheel-test",
        wheel_probe,
    );
}

fn wheel_probe(cx: &mut App, ext: &Extension) {
    use gpui::AppContext;
    use yard_app::Page;

    root(cx, ext);
    for index in 0..64 {
        ext.register_page(
            cx,
            Page::new(format!("tab-{index}")).title(format!("Long document {index}")),
            |_, cx| cx.new(|_| gpui::Empty).into(),
        );
    }
    let ext = ext.clone();
    cx.observe_new::<Shell>(move |_, _, cx| {
        let ext = ext.clone();
        cx.defer(move |cx| {
            cx.windows()[0]
                .update(cx, |_, window, cx| {
                    window.activate_window();
                    for index in 0..64 {
                        ext.open_page(window, cx, &format!("tab-{index}"));
                    }
                    let action = cx
                        .build_action("yard::SelectNextPage", None)
                        .expect("page action");
                    window.dispatch_action(action, cx);
                    window.on_next_frame(check_tab_wheel);
                })
                .expect("native shell window");
        });
    })
    .detach();
}

fn check_tab_wheel(window: &mut Window, cx: &mut App) {
    let geometry = catch_unwind(AssertUnwindSafe(|| {
        window.refresh();
        window.draw(cx).clear(cx);
        let title = node_bounds(window, cx, "title_bar").expect("title bar");
        let selected = selected_page_title(window, cx);
        let (position, before) = (1..=(title.size.width.as_f32() / 24.) as i32)
            .map(|step| point(title.left() + px(step as f32 * 12.), title.center().y))
            .find_map(|position| {
                synthetic_click(window, cx, position);
                let id = selected_page_title(window, cx);
                (id != selected).then_some((position, id))
            })
            .expect("the sampled point is over a title tab");
        assert!(!before.is_empty());
        let native_window = unsafe { GetActiveWindow() };
        assert_ne!(native_window, 0, "active native shell window");
        (native_window, window.scale_factor(), position, before)
    }));
    let (native_window, scale, position, before) = match geometry {
        Ok(geometry) => geometry,
        Err(error) => {
            RESULT.set(Some(Err(error)));
            cx.quit();
            return;
        }
    };
    let handle = window.window_handle();
    let wheel = cx.background_executor().spawn(async move {
        catch_unwind(|| {
            assert_eq!(
                hit_test(native_window, position, scale),
                1,
                "HTCLIENT on the tab"
            );
            send_tab_wheel(native_window, position, scale);
        })
    });
    cx.spawn(async move |cx| {
        let result = wheel.await.and_then(|()| {
            catch_unwind(AssertUnwindSafe(|| {
                handle
                    .update(cx, |_, window, cx| {
                        assert!(
                            selected_page_title(window, cx) == before,
                            "the wheel did not select a tab"
                        );
                        window.refresh();
                        window.draw(cx).clear(cx);
                        synthetic_click(window, cx, position);
                        let after = selected_page_title(window, cx);
                        assert_ne!(after, before, "the horizontal wheel moved the strip");
                    })
                    .expect("native shell window");
            }))
        });
        RESULT.set(Some(result));
        cx.update(|cx| cx.quit());
    })
    .detach();
}

fn send_tab_wheel(window: isize, position: Point<Pixels>, scale: f32) {
    const WM_MOUSEHWHEEL: u32 = 0x020E;
    const SMTO_ABORTIFHUNG: u32 = 0x0002;
    const WHEEL_DELTA: usize = 120;

    let mut point = NativePoint {
        x: (f32::from(position.x) * scale).round() as i32,
        y: (f32::from(position.y) * scale).round() as i32,
    };
    assert_ne!(unsafe { ClientToScreen(window, &mut point) }, 0);
    let mut result = 0;
    let sent = unsafe {
        SendMessageTimeoutW(
            window,
            WM_MOUSEHWHEEL,
            (20 * WHEEL_DELTA) << 16,
            pack(&point),
            SMTO_ABORTIFHUNG,
            2000,
            &mut result,
        )
    };
    assert_ne!(sent, 0, "Win32 horizontal wheel message");
}

fn selected_page_title(window: &mut Window, cx: &mut App) -> String {
    if !window.is_a11y_active() {
        const WM_GETOBJECT: u32 = 0x003D;
        const UIA_ROOT_OBJECT_ID: isize = -25;
        const SMTO_ABORTIFHUNG: u32 = 0x0002;
        let native_window = unsafe { GetActiveWindow() };
        assert_ne!(native_window, 0, "active native shell window");
        let mut result = 0;
        // Request the native provider, which activates AccessKit before the draw.
        let sent = unsafe {
            SendMessageTimeoutW(
                native_window,
                WM_GETOBJECT,
                0,
                UIA_ROOT_OBJECT_ID,
                SMTO_ABORTIFHUNG,
                2000,
                &mut result,
            )
        };
        assert_ne!(sent, 0, "native accessibility activation");
    }
    window.refresh();
    window.draw(cx).clear(cx);
    assert!(window.is_a11y_active(), "native accessibility is active");
    a11y::last_tree(window)
        .nodes
        .iter()
        .find_map(|(_, node)| {
            (node.role() == gpui::Role::Main).then(|| node.label().unwrap_or_default().to_owned())
        })
        .expect("body main landmark")
}
