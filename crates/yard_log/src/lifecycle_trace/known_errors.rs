//! A known error is an ERROR that is understood but cannot be fixed in the application yet.
//! Add entries only with a specific target and message substrings. Review entries
//! whenever the Zed revision is bumped and remove them once the error no longer occurs.

pub(crate) struct KnownError {
    /// Stable identifier attached to matching lifecycle lines.
    pub slug: &'static str,
    /// Exact log target that emits the error.
    pub target: &'static str,
    /// Substrings that must all appear in the error message.
    pub message_contains: &'static [&'static str],
    /// Allowed log sources. An empty slice accepts any source.
    pub sources: &'static [Source],
    /// Understood cause and what would fix the error.
    #[expect(
        dead_code,
        reason = "Registry documentation for reviewing upstream errors"
    )]
    pub reason: &'static str,
    /// Issue or change tracking the fix, when available.
    #[expect(
        dead_code,
        reason = "Registry documentation for reviewing upstream errors"
    )]
    pub tracking: Option<&'static str>,
}

pub(crate) struct Source {
    /// Inclusive range of source lines.
    pub lines: (u32, u32),
    /// Required message prefix, when specified.
    pub message_starts_with: Option<&'static str>,
}

// TODO(gpui-active-status-after-close): In gpui_platform_macos/src/window.rs,
// window_did_change_key_status queues activate_callback, which can run after
// close. Keep this until MacWindow::drop clears it. In gpui_platform_windows/src/window.rs,
// WindowsWindow::drop already unregisters and clears active_status_change.
// Verify the fix on the Windows runner.
// https://github.com/Riso-platform-factory/YARD/issues/2
pub(crate) const KNOWN_ERRORS: &[KnownError] = &[
    KnownError {
        slug: "gpui-active-status-after-close",
        target: "gpui::window",
        message_contains: &[
            "handling active status change for window",
            "window not found",
        ],
        sources: &[],
        reason: "Both platforms run GPUI's active-status callback (gpui/src/window.rs:2446-2476) in a task, so a change reported before the window is removed can run after it, and the callback finds no window. GPUI's close callback only queues the removal. On macOS, window_did_change_key_status queues the activate callback (gpui_platform_macos/src/window.rs:3639 and 3718-3721). When AppKit closes the window, close_window runs the close callback and then [super close] (gpui_platform_macos/src/window.rs:3740-3765), and the resign-key it causes queues the callback after the queued removal. When GPUI removes the window first, MacWindow::drop clears the delegate before it schedules the native close (gpui_platform_macos/src/window.rs:1506-1542), so that close sends nothing, but a key change queued earlier still runs after the removal; the drop clears the visibility callback and not the activate one. On Windows, handle_activate_msg handles WM_ACTIVATE (gpui_platform_windows/src/window/events.rs:860), and WindowsWindow::drop now clears active_status_change after unregistering (gpui_platform_windows/src/window.rs:931-936). Zed closes its windows the same way and gets the same line on macOS. Fixed upstream by dropping the active-status callback with the window, or by skipping it for a closed window.",
        tracking: None,
    },
    // TODO(gpui-hover-status-after-close): In gpui_platform_windows/src/window/events.rs,
    // handle_mouse_leave_msg and start_tracking_mouse can still report hover after
    // close. Remove this when WindowsWindow::drop clears hovered_status_change.
    // https://github.com/Riso-platform-factory/YARD/issues/63
    KnownError {
        slug: "gpui-hover-status-after-close",
        target: "gpui::window",
        message_contains: &[
            "handling hover status change for window",
            "window not found",
        ],
        sources: &[],
        reason: "This close-time race is Windows only. GPUI's hover-status callback updates the window synchronously and logs when it is missing (gpui/src/window.rs:2493-2509). After GPUI removes the window (gpui/src/app.rs:3457-3458), WindowsWindow::drop clears active_status_change, visibility_change and request_frame, leaves hovered_status_change in place, hides the native window and schedules DestroyWindow in a task (gpui_platform_windows/src/window.rs:931-950). In that gap, WM_MOUSELEAVE can trigger handle_mouse_leave_msg and WM_MOUSEMOVE can trigger start_tracking_mouse via handle_mouse_move_msg. Both paths can invoke the hover-status callback synchronously for the missing window (gpui_platform_windows/src/window/events.rs:349-350 and 1694-1695, respectively). On macOS, on_hover_status_change is a no-op (gpui_platform_macos/src/window.rs:2275). Linux removes the window and its pointer focus synchronously during drop (gpui_platform_linux/src/linux/wayland/window.rs:829 and x11/window.rs:949), so normal close does not leave this gap. GPUI could clear the hover-status callback on drop or skip it for a closed window.",
        tracking: Some("Riso-platform-factory/YARD#2"),
    },
    // TODO(gpui-windows-redraw-after-destroy): This entry tolerates GPUI's vsync thread redrawing a window that was just destroyed. Remove it when gpui_platform_windows is verified on the Windows runner.
    // https://github.com/Riso-platform-factory/YARD/issues/64
    KnownError {
        slug: "gpui-windows-redraw-after-destroy",
        target: "gpui_platform_windows::window::registry",
        message_contains: &["Invalid window handle.", "0x80070578"],
        sources: &[Source {
            lines: (153, 153),
            message_starts_with: None,
        }],
        reason: "Before GPUI ae352876, the vsync thread called RedrawWindow on every tracked window while DestroyWindow ran before the window left the registry, failing with ERROR_INVALID_WINDOW_HANDLE. At ae352876, RedrawWindow is called at gpui_platform_windows/src/window/registry.rs:151 (logged via log_err at line 153) and Drop for WindowsWindow calls self.inner.unregister() synchronously before DestroyWindow (gpui_platform_windows/src/window.rs:931). Keep this entry until the Windows runner verifies it can be removed.",
        tracking: None,
    },
    // TODO(wgpu-gl-probe-without-drm): In gpui_renderer_wgpu/src/wgpu_context.rs,
    // new_with_surface falls back to WgpuContext::instance (Vulkan and GL)
    // without hardware Vulkan. Remove this when software Vulkan can run
    // without probing EGL on systems with no DRM device.
    // https://github.com/Riso-platform-factory/YARD/issues/9
    KnownError {
        slug: "wgpu-egl-initialize-without-drm",
        target: "wgpu_hal::gles::egl",
        message_contains: &[
            "EGL 'eglInitialize' code 0x3001",
            "DRI2: failed to load driver",
        ],
        sources: &[],
        reason: "When no hardware Vulkan adapter is available, WgpuContext::new_with_surface falls back to WgpuContext::instance, which requests Backends::VULKAN | Backends::GL (gpui_renderer_wgpu/src/wgpu_context.rs:552-558 and 483-485). On a system without a DRM device, such as a CI runner with Xorg's dummy driver, wgpu-hal's GL backend calls eglInitialize, Mesa cannot load a DRI2 driver, and EGL reports EGL_NOT_INITIALIZED (0x3001) through wgpu-hal's EGL debug callback as an error. wgpu then chooses the Vulkan adapter (llvmpipe), which renders correctly, so nothing fails. Fixed by not probing GL when a Vulkan adapter is found, or by letting the application choose the backends.",
        tracking: None,
    },
    // TODO(x11-no-xinput-pointer): This entry tolerates an X display without a pointer device. Remove it when gpui_platform_linux logs a display without pointers below the error level.
    // https://github.com/Riso-platform-factory/YARD/issues/10
    KnownError {
        slug: "gpui-x11-no-xinput-pointers",
        target: "gpui_platform_linux::linux::x11::client",
        message_contains: &["Found no xinput mouse pointers."],
        sources: &[],
        reason: "gpui_platform_linux's X11 client lists the XInput pointer devices when it starts and logs an error when it finds none (gpui_platform_linux/src/linux/x11/client.rs:2541). A display without a mouse, such as Xorg's dummy driver on a CI runner, has none; the window still opens and draws, and only scrolling by pointer has no device to come from. Fixed upstream by logging this case as a warning or less.",
        tracking: None,
    },
    #[cfg(target_os = "windows")]
    GPUI_WINDOWS_TOAST_REENTRANCY,
];

// TODO(gpui-windows-toast-reentrancy): In gpui_platform_windows/src/system_notifications.rs,
// Toasts::run now uses a dedicated COM thread. Remove this once the Windows
// runner confirms that toast operations no longer reenter the borrowed App.
// https://github.com/Riso-platform-factory/YARD/issues/1
#[cfg_attr(
    not(any(test, target_os = "windows")),
    expect(
        dead_code,
        reason = "Windows registry entry exercised by tests on every platform"
    )
)]
const GPUI_WINDOWS_TOAST_REENTRANCY: KnownError = KnownError {
    slug: "gpui-windows-toast-reentrancy",
    target: "gpui::window",
    message_contains: &["RefCell already borrowed", "mutable App borrow"],
    sources: &[
        Source {
            lines: (2178, 2178),
            message_starts_with: Some("reading power state for frame request"),
        },
        Source {
            lines: (2310, 2310),
            message_starts_with: Some("drawing and presenting frame"),
        },
        Source {
            lines: (2339, 2339),
            message_starts_with: Some("scheduling follow-up frame"),
        },
    ],
    reason: "Before GPUI ae352876, gpui_windows called WinRT CreateToastNotifierWithId, ToastNotifier::Show, and ToastNotifier::Hide synchronously on the UI thread (OleInitialize), allowing COM's modal loop to dispatch WM_PAINT and WM_NCHITTEST while the App was borrowed. At ae352876, gpui_platform_windows/src/system_notifications.rs moves toast calls onto a dedicated COINIT_MULTITHREADED thread. Keep this entry until the Windows runner verifies it can be removed.",
    tracking: Some("zed-industries/zed#65799; Riso-platform-factory/YARD#1"),
};

pub(crate) fn find<'a>(
    list: &'a [KnownError],
    target: &str,
    line: Option<u32>,
    message: &str,
) -> Option<&'a KnownError> {
    list.iter().find(|error| {
        error.target == target
            && error.matches_source(line, message)
            && error
                .message_contains
                .iter()
                .all(|part| message.contains(part))
    })
}

impl KnownError {
    fn matches_source(&self, line: Option<u32>, message: &str) -> bool {
        self.sources.is_empty()
            || line.is_some_and(|line| {
                self.sources.iter().any(|source| {
                    let (first, last) = source.lines;
                    (first..=last).contains(&line)
                        && source
                            .message_starts_with
                            .is_none_or(|prefix| message.starts_with(prefix))
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_only_the_specific_target_and_all_substrings() {
        let message = "handling active status change for window WindowId(1v1): window not found";
        assert_eq!(
            find(KNOWN_ERRORS, "gpui::window", None, message)
                .unwrap()
                .slug,
            "gpui-active-status-after-close"
        );
        assert!(find(KNOWN_ERRORS, "other", None, message).is_none());
        for message in [
            "handling active status change for window",
            "window not found",
        ] {
            assert!(find(KNOWN_ERRORS, "gpui::window", None, message).is_none());
        }
    }

    #[test]
    fn matches_gpui_hover_status_change_after_close() {
        let target = "gpui::window";
        let message = "handling hover status change for window WindowId(1v1): window not found";
        for line in [None, Some(2238)] {
            assert_eq!(
                find(KNOWN_ERRORS, target, line, message).map(|error| error.slug),
                Some("gpui-hover-status-after-close"),
                "{line:?}"
            );
        }
        for other_target in ["other", "gpui_platform_windows::window"] {
            assert!(
                find(KNOWN_ERRORS, other_target, None, message).is_none(),
                "{other_target}"
            );
        }
        for message in [
            "handling hover status change for window",
            "window not found",
        ] {
            assert!(
                find(KNOWN_ERRORS, target, None, message).is_none(),
                "{message}"
            );
        }
    }

    #[test]
    fn matches_a_redraw_of_a_destroyed_window_in_gpui_platform_windows_s_registry_only() {
        let target = "gpui_platform_windows::window::registry";
        let message = "Invalid window handle. (0x80070578)";
        // The RedrawWindow call of the vsync thread, logged via log_err at line 153.
        assert_eq!(
            find(KNOWN_ERRORS, target, Some(153), message).unwrap().slug,
            "gpui-windows-redraw-after-destroy"
        );
        // Any other line in registry.rs is not this race.
        for line in [Some(150), Some(152), Some(154), Some(480), None] {
            assert!(
                find(KNOWN_ERRORS, target, line, message).is_none(),
                "{line:?}"
            );
        }
        // Nor is the same failure elsewhere in gpui_platform_windows.
        for other_target in [
            "gpui_platform_windows::platform",
            "gpui_platform_windows::window",
        ] {
            assert!(
                find(KNOWN_ERRORS, other_target, Some(153), message).is_none(),
                "{other_target}"
            );
        }
        for message in [
            "Invalid window handle (0x80040102)",
            "Access is denied. (0x80070005)",
            "Invalid window handle.",
        ] {
            assert!(
                find(KNOWN_ERRORS, target, Some(153), message).is_none(),
                "{message}"
            );
        }
    }

    #[test]
    fn matches_wgpu_s_egl_probe_without_a_drm_device() {
        let target = "wgpu_hal::gles::egl";
        let message = "EGL 'eglInitialize' code 0x3001: DRI2: failed to load driver";
        assert_eq!(
            find(KNOWN_ERRORS, target, None, message).unwrap().slug,
            "wgpu-egl-initialize-without-drm"
        );
        assert!(find(KNOWN_ERRORS, "wgpu_hal::gles", None, message).is_none());
        for message in [
            "EGL 'eglInitialize' code 0x3001: some other failure",
            "EGL 'eglCreateContext' code 0x3001: DRI2: failed to load driver",
            "EGL 'eglInitialize' code 0x3003: DRI2: failed to load driver",
        ] {
            assert!(
                find(KNOWN_ERRORS, target, None, message).is_none(),
                "{message}"
            );
        }
    }

    #[test]
    fn matches_an_x11_display_without_xinput_pointers() {
        let target = "gpui_platform_linux::linux::x11::client";
        let message = "Found no xinput mouse pointers.";
        assert_eq!(
            find(KNOWN_ERRORS, target, None, message).unwrap().slug,
            "gpui-x11-no-xinput-pointers"
        );
        assert!(
            find(
                KNOWN_ERRORS,
                "gpui_platform_linux::linux::x11::window",
                None,
                message
            )
            .is_none()
        );
        assert!(find(KNOWN_ERRORS, target, None, "Found no xinput keyboards.").is_none());
    }

    #[test]
    fn entries_have_unique_nonempty_slugs_and_message_substrings() {
        let mut slugs = std::collections::HashSet::new();
        for error in KNOWN_ERRORS {
            assert!(!error.slug.is_empty());
            assert!(slugs.insert(error.slug));
            assert!(!error.message_contains.is_empty());
        }
    }

    const WINDOWS_TOAST_REENTRANCY_TARGET: &str = "gpui::window";
    const WINDOWS_TOAST_REENTRANCY_CASES: &[(Option<u32>, &str)] = &[
        (
            Some(2178),
            "reading power state for frame request for window WindowId(1v1): RefCell already borrowed: attempted mutable App borrow at crates\\gpui\\src\\window.rs:2178:22; existing mutable borrow group began at crates\\gpui\\src\\window.rs:2245:22",
        ),
        (
            Some(2310),
            "drawing and presenting frame for window WindowId(1v1): RefCell already borrowed: attempted mutable App borrow at crates\\gpui\\src\\window.rs:2310:30; existing mutable borrow group began at crates\\gpui\\src\\window.rs:2245:22",
        ),
        (
            Some(2339),
            "scheduling follow-up frame for window WindowId(1v1): RefCell already borrowed: attempted mutable App borrow at crates\\gpui\\src\\window.rs:2339:22; existing mutable borrow group began at crates\\gpui\\src\\window.rs:2245:22",
        ),
    ];

    #[cfg(target_os = "windows")]
    #[test]
    fn matches_gpui_windows_toast_reentrancy_on_windows() {
        for &(line, message) in WINDOWS_TOAST_REENTRANCY_CASES {
            assert_eq!(
                find(KNOWN_ERRORS, WINDOWS_TOAST_REENTRANCY_TARGET, line, message)
                    .map(|error| error.slug),
                Some("gpui-windows-toast-reentrancy"),
                "{line:?}: {message}"
            );
        }
    }

    #[test]
    fn rejects_unrelated_refcell_errors_for_windows_toast_reentrancy() {
        let hit_test = r"hit-testing window controls for window WindowId(1v1): RefCell already borrowed: attempted mutable App borrow at crates\gpui\src\window.rs:2526:22; existing mutable borrow group began at crates\gpui\src\window.rs:2514:22";
        assert!(
            find(
                &[GPUI_WINDOWS_TOAST_REENTRANCY],
                WINDOWS_TOAST_REENTRANCY_TARGET,
                Some(2540),
                hit_test
            )
            .is_none()
        );
        let (line, valid_message) = WINDOWS_TOAST_REENTRANCY_CASES[0];
        let single_entry = &[GPUI_WINDOWS_TOAST_REENTRANCY];
        for (fixture, entries) in [
            ("KNOWN_ERRORS", KNOWN_ERRORS),
            ("single-entry", single_entry),
        ] {
            for other_target in [
                "gpui_platform_windows::window",
                "gpui_platform_windows::platform",
                "gpui::app",
            ] {
                assert!(
                    find(entries, other_target, line, valid_message).is_none(),
                    "{fixture}: {other_target}"
                );
            }
            for message in [
                "handling active status change for window WindowId(1v1): RefCell already borrowed: attempted mutable App borrow at crates\\gpui\\src\\window.rs:2185:22",
                "dispatching input event for window WindowId(1v1): RefCell already borrowed: attempted mutable App borrow at crates\\gpui\\src\\window.rs:2245:22",
                "RefCell already borrowed",
                "reading power state for frame request for window WindowId(1v1): RefCell already borrowed",
                "reading power state for frame request for window WindowId(1v1): attempted mutable App borrow",
                "while handling input: reading power state for frame request for window WindowId(1v1): RefCell already borrowed: attempted mutable App borrow",
            ] {
                assert!(
                    find(entries, WINDOWS_TOAST_REENTRANCY_TARGET, line, message).is_none(),
                    "{fixture}: {message}"
                );
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn does_not_match_gpui_windows_toast_reentrancy_off_windows() {
        for &(line, message) in WINDOWS_TOAST_REENTRANCY_CASES {
            for line in [line, None] {
                assert!(
                    find(KNOWN_ERRORS, WINDOWS_TOAST_REENTRANCY_TARGET, line, message).is_none(),
                    "{line:?}: {message}"
                );
            }
        }
    }

    #[test]
    fn matches_each_windows_toast_reentrancy_operation() {
        let entries = &[GPUI_WINDOWS_TOAST_REENTRANCY];
        for &(line, message) in WINDOWS_TOAST_REENTRANCY_CASES {
            assert_eq!(
                find(entries, WINDOWS_TOAST_REENTRANCY_TARGET, line, message)
                    .map(|error| error.slug),
                Some("gpui-windows-toast-reentrancy")
            );
            for wrong_line in [None, Some(line.unwrap() + 1)] {
                assert!(
                    find(
                        entries,
                        WINDOWS_TOAST_REENTRANCY_TARGET,
                        wrong_line,
                        message
                    )
                    .is_none()
                );
            }
        }
    }

    #[test]
    fn rejects_windows_toast_reentrancy_message_at_another_operations_line() {
        let entries = &[GPUI_WINDOWS_TOAST_REENTRANCY];
        for &(line, message) in WINDOWS_TOAST_REENTRANCY_CASES {
            for &(other_line, _) in WINDOWS_TOAST_REENTRANCY_CASES {
                if other_line != line {
                    assert!(
                        find(
                            entries,
                            WINDOWS_TOAST_REENTRANCY_TARGET,
                            other_line,
                            message
                        )
                        .is_none(),
                        "{other_line:?}: {message}"
                    );
                }
            }
        }
    }
}
