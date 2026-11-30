use super::*;
use gpui::{App, Window};
use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
};
use yard_shell::{Shell, node_bounds};

thread_local! {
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
    ext.place(cx, "x", "probe.card", SECONDARY, "children");
    cx.observe_new::<Shell>(|_, _, cx| {
        cx.defer(|cx| {
            cx.windows()[0]
                .update(cx, |_, window, cx| {
                    window.activate_window();
                    window.dispatch_action(
                        cx.build_action("yard::ToggleSecondarySideBar", None)
                            .unwrap(),
                        cx,
                    );
                    window.on_next_frame(check);
                })
                .expect("native shell window");
        });
    })
    .detach();
}

fn check(window: &mut Window, cx: &mut App) {
    let geometry = catch_unwind(AssertUnwindSafe(|| {
        window.refresh();
        window.draw(cx).clear(cx);
        let title = node_bounds(cx, TITLE).expect("title bar");
        let flank = node_bounds(cx, SECONDARY).expect("right flank");
        let content = node_bounds(cx, "x").expect("right tab content");
        assert!((content.top() - title.bottom()).abs() <= px(0.5));
        let native_window = unsafe { GetActiveWindow() };
        assert_ne!(native_window, 0, "active native shell window");
        (native_window, window.scale_factor(), title, flank)
    }));
    let (native_window, scale, title, flank) = match geometry {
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
            for (offset, expected) in [(90., 8), (54., 9), (18., 20), (125., 2)] {
                let actual = hit_test(native_window, point(flank.right() - px(offset), y), scale);
                assert_eq!(
                    actual, expected,
                    "caption hit test at {offset}px from the edge"
                );
            }
            let tab = hit_test(native_window, point(flank.left() + px(20.), y), scale);
            assert_eq!(tab, 1, "HTCLIENT on the tab itself");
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
fn windows_hit_test_distinguishes_buttons_blank_space_and_tabs() {
    // Window controls and title area: native hit testing sees the buttons and
    // blank caption space while the actual tab remains ordinary client input.
    let mut app = yard::startup::application().workbench_with(inset_title());
    app.product.name = "Yard Caption Test";
    app.product.identifier = "test.yard.caption";
    app.url_scheme = "yard-caption-test";
    let variable = app.product.home_variable();
    let home = PathBuf::from(
        std::env::var_os(&variable)
            .unwrap_or_else(|| panic!("set {variable} to a new empty directory")),
    );
    assert!(
        std::fs::read_dir(&home).unwrap().next().is_none(),
        "{variable} must be empty"
    );

    // The shared fixture registers probe.card, including the right tab's content.
    // GPUI's Windows quit posts WM_QUIT and returns to libtest.
    yard_app::run(app, &[("probe", probe)], |_, _| Vec::new());
    if let Err(error) = RESULT.take().expect("ran the native caption probe") {
        std::panic::resume_unwind(error);
    }
}
