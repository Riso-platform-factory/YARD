# screenshot

Renders YARD's production window into a PNG with GPUI's headless renderer, so no display server is needed. It is for CI runners, where a real window can't be captured: on GitHub's Linux runner, wgpu on llvmpipe never shows its frames in an X11 window, and Zed's own build behaves the same there.

    cargo run -p screenshot -- --out <file.png> [--width 1280 --height 800]

- **What it draws.** The window is built by the same code as the app:
  - `yard_app::start_logs`;
  - `yard_app::init`, with the app's extensions and menus;
  - `yard_app::open_window`, at the given size and scale 1.
- **How it differs from a normal launch.** A launch with a saved session restores its windows and layers, while the tool starts from fresh settings and no session. GPUI's headless platform always reports a light appearance, so `--appearance dark|light` (default light) sets the theme mode for the capture. Native window controls (macOS traffic lights) and the window manager's frame are not drawn.
- **The gallery.** `--view gallery --gallery <case>` draws the same window with the UI kit's gallery as its content, from `ui_gallery::init` with `UI_GALLERY=<case>`; `--gallery <page>` shows that page alone, and `--gallery menu-open`, `popover-open`, or `dropdown-open` opens that surface on the first frame.
- **The baseline.** `cargo xtask gallery-baseline [--out <dir>] [--dry-run]` runs the tool for every gallery page and open surface in both appearances and writes `examples/ui_gallery/baseline/<appearance>/<page>.png`; `--dry-run` lists the files.
- **Nothing real is touched.** `YARD_HOME` points at a fresh temporary folder, which is removed on exit.
- **Renderers.** Metal on macOS, wgpu on Linux. Other systems have no headless renderer yet; there the tool exits with code 1.
- **Failures.** Exit code 1, with an ERROR in the `screenshot-capture` group, when the capture or the write fails. A group that ends ⚠ logged only known errors, such as wgpu's EGL probe on a machine without a GPU device.
- **Logging.** `YARD_LIFECYCLE=info,screenshot=debug` shows the capture's steps.

The tests need a GPU and are ignored by default:

    cargo test -p screenshot -- --ignored
