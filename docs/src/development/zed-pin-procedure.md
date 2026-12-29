# zed-pin-procedure: moving the GPUI and Zed pin

Stability row S14.

YARD builds on one GPUI revision (`zed-industries/gpui`) and on the Zed revision that uses it (`zed-industries/zed`, for `ui`, `theme`, `http_client_tls`, `reqwest_client`, and `zlog`). Both are pinned by `rev` in the root `Cargo.toml`. This page is the procedure for moving them, written from the first move (2026-12, from Zed `ddb90e5`, whose repository then held GPUI, to GPUI `ae352876` with Zed `51241d4560`; YARD `6824d32d` is the last commit on the old pin, tracked in [#199](https://github.com/Riso-platform-factory/YARD/issues/199)). Each step names the commit that did it then.

## Before the move

1. **Pick the pair.** Take a Zed revision and the GPUI revision its `Cargo.lock` names, so `gpui` is one package in the tree. Never pin a GPUI that no Zed release uses.
2. **Read what changed.** Diff the two GPUI revisions and the Zed crates YARD uses. List, in the tracking issue:
   - renamed or split crates and features;
   - removed or deprecated APIs YARD calls;
   - new versions of AccessKit, Taffy, and wgpu in the lock;
   - changes to the platform traits that YARD's test doubles implement;
   - the "waits on GPUI" issues whose upstream cause may be gone.
3. **Take Zed's crate patches.** Copy the `[patch.crates-io]` entries that the new Zed has and that YARD's dependencies need (`15f1ef6a`: `calloop`, `khronos-egl`).
4. **Prepare the tests.** When GPUI's test macro or runtime changes how tests start, fix that first, on its own (`caf5800c`, `ea969f81`: every test binary installs its logger before `main`).

## The move

5. **Bump the pins in one commit** (`081702a6`): every `rev` in `Cargo.toml`, the renamed packages and features, and the code that the build needs to compile and pass its tests. Allow a deprecation only where removing it is a change of its own, with a TODO and its issue. Restamp the production parts that changed, after showing the diff.
6. **Fix the other systems' builds** on the Linux and Windows runners (`b6ccf700`). A behaviour the move broke and that YARD cannot fix gets a TODO and an issue (`b751e920`: #218, #219).
7. **Remove the deprecation allowances** (`886ce863`), each call moved to the new API, with a source check that refuses new ones (`app/yard/tests/no_deprecation_allowances.rs`).
8. **Fix what Zed's types changed under YARD** (`cdc88806`: one check for Zed's element roots, #122).

## After the move

9. **Walk the "waits on GPUI" list.** For each TODO that names an upstream cause, read the cause at the new pin:
   - fixed and checkable here: the issue becomes a fix in the next issue batch;
   - fixed, but only a runner or a person can see it: the TODO says which check removes it;
   - still there: bring the TODO's text to the new file names and lines.

   Every issue gets a comment with the source file and line at the new pin, and the roadmap rows that wait on GPUI follow (C2 slice 6).
10. **Look for behaviour that changes without an error:**
    - saved window bounds: open a `window.json` written by the old pin with the new one, then restart twice; a one-time shift is noted here, a shift on every restart is a bug;
    - the UI kit: `cargo xtask gallery-baseline`, compared image by image with the baseline of the old pin, and captured again in its own commit when the change is understood;
    - text layout and bidi: the text tests, and the tour GIFs where text moved.
11. **Run the three systems:** the full checks on macOS, and the YARD-testing runners on Linux and Windows with the pin moved there too.

## What the first move found

- Saved window bounds: see [Saved windows](#saved-windows).
- The UI kit: see [The gallery](#the-gallery).
- Every known break of #199 item 6 was handled by the commits above; no old crate name remains outside comments that were corrected in C2 slice 6.

### Saved windows

`window.json` holds YARD's own format (logical pixels as `f32`, and the display's uuid), not GPUI's types, so the file still loads. GPUI changed how it measures a window: on macOS it now opens the window with `contentRectForFrameRect:`, and on Windows `bounds()` now measures `DWMWA_EXTENDED_FRAME_BOUNDS` and restores with asymmetric invisible borders.

- **macOS:** no shift. A build of the old pin opened a placed window (200, 150, 1200 × 800) and saved it; the new pin opened that home three times at the same place and size, and saved the same numbers each time. YARD's window draws its own title bar, so its frame and its content rectangle are the same, and the new `contentRectForFrameRect:` changes nothing for it. `session.json` holds the same bounds and wins over `window.json` at startup; both stayed equal.
- **Linux and Windows:** the YARD-testing cases `window-restart-windowed` and `window-restart-maximized` place the window through X11 or Win32, quit, and start twice in the same home; the saved file and the system's rectangles must stay within 1 logical pixel.

### The gallery

`cargo xtask gallery-baseline` at the new pin, against the capture of `3004d8e0` (`5b5ba71c`): 37 of 52 images are the same byte for byte. Of the 15 that changed, two pages changed because of YARD's own later work (the icon page's curated set, the Windows caption glyphs' text colour). The other changes come from GPUI: shadow edges, at most 5 per colour channel, from its blurred rounded-rectangle shadow shader, and dashed dividers 1 off in blue, from its path coverage. No layout or text placement moved.

## Not in this procedure

- Recording the pinned revisions in the ledger waits for S12 (`ledger-coverage`).
- YARD names for theme colour keys are C2 slice 7.
