# Tour GIFs

Row S46 of the [stability roadmap](./stability-roadmap.md). It needs [Tour Tabs](./tour-tabs.md) (S45).

## The problem

The README shows the sample application in one GIF, `docs/src/images/yard-tour.gif`. How it was made is not recorded anywhere, so it cannot be made again. No other part has a picture: to see what a tour shows, a person must build and run it.

## The contract

`examples/screenshot` records each tour off screen into a GIF. Each feature's page in the docs opens with that GIF, the way the README does.

### 1. The recorder

`examples/screenshot` gains a `record` feature. It turns on `yard/dev` and the `gif` crate. Without it, the tool is what it is today, production only, as `cargo xtask` gallery baselines need.

```sh
cargo run -p screenshot --features record -- record <tour>… [--out-dir docs/src/images/tours]
cargo run -p screenshot --features record -- record --all
```

Each tour is recorded in its own process, which the tool starts for each one. The tool:
- makes a new temporary `<PREFIX>_HOME`;
- sets the language to English and the theme to the storyboard's appearance, light by default;
- boots the dev catalog of [Tour Tabs](./tour-tabs.md).

What it then shows depends on the tour's kind:
- **Page tour:** the tour's tab, opened on the storyboard's case.
- **Own-window tour:** the tour's variable, set to that case, before the application starts.

The window is 960 × 600 at scale 1, drawn with the same headless renderer and text system as `screenshot` today. No window is shown on the screen, and nothing takes the pointer, the keyboard or the focus.

The recorder never reaches the system:
- It installs the memory and fake services of `yard_test`'s `TestApp`: tray, secrets, login item, Dock and taskbar, system events, global shortcuts, spell checking, and the test platform's clipboard and dialogs.
- What the system itself would show outside the window is not in the GIF: a notification banner, a file or print dialog, a tray menu, the Dock. Examples are `notification_tour`, `file_dialog_tour`, `printing_tour` and `tray_tour`. Their storyboards end on what the window shows, and their captions say what the system shows next.

### 2. Storyboards

Each tour has `examples/<tour>/storyboard.toml`:

```toml
alt = "The context menu tour: a right click opens the menu, Sort by Date is checked"
caption = "Right click on the list, then choose Sort by Date."
case = "1"              # optional: the tour's case, as its variable gives it
appearance = "light"    # optional: light or dark

[[step]]
hold = 1500             # the first frame, before any step

[[step]]
click = "context-menu-tour-list"   # a debug selector
button = "right"                   # optional: left by default
hold = 1200

[[step]]
type = "Report"
hold = 800

[[step]]
key = "down"
hold = 600
```

Each step is one of:

| Step | What it does |
|---|---|
| `click` | Clicks a debug selector, with an optional `button`. |
| `hover` | Hovers over a debug selector. |
| `type` | Types text into the focused field. |
| `key` | Presses a keystroke as YARD writes it. |
| `wait` | Lets time pass, in ms, without a frame. |

After each step, the recorder:
1. advances the application's clock until nothing is left to run, plus the step's `wait`;
2. draws;
3. takes one frame, shown for `hold` ms (1 000 by default).

A frame identical to the one before is not kept; its `hold` is added to the one before. Each storyboard lasts 4 to 20 seconds in total.

A selector that matches nothing, or a step the window refuses, stops the recording with an error that names the step. No file is written then.

Each step acts through real input: a mouse down and up on the element's bounds, or a key down and up. It never sends an action directly, so a GIF shows what a person's click or key really does.

A click is accepted when the window handles the mouse down or up, when focus moves into the clicked element, or when the element's own pixels change after the click. The pixel evidence counts only if two captures of the element just before the click were equal; an element that changes on its own must be handled or focused instead. An update that starts on its own right after those captures can still pass for the click's effect, so the lead looks at every GIF's frames before they are committed.

### 3. Encoding

The recorder writes the GIF with the `gif` crate (MIT OR Apache-2.0, already in `Cargo.lock`).

The image:
- one global palette of at most 128 colors, taken from all frames;
- no dithering;
- every frame after the first holds only the rectangle that changed, over the frame before, with a transparent index for the pixels that did not change;
- the GIF loops forever.

Each GIF is at most 800 KB. A larger one is refused with its size, and no file is written. The storyboard is then shortened.

### 4. Files

- **The GIFs:** `docs/src/images/tours/<tour>.gif`.
- **The manifest:** `docs/src/images/tours/manifest.json`, one entry per tour, in catalog order. Each entry holds the SHA-256 of its storyboard file, the GIF's size in bytes, its frame count and its length in ms. The recorder writes it.
- **The README GIF:** `docs/src/images/yard-tour.gif` is recorded again from `app/yard/storyboard.toml`, the sample application with production code only, as the README describes it (the command palette, the settings editor, the dark theme, Vietnamese).

  This GIF keeps its size of 960 wide and its 800 KB limit. A size of 960 × 600 instead of 960 × 614 is accepted.

### 5. The docs

Each tour's GIF opens the feature's page under `docs/src/development/`, right under the page title:

```html
<p><img src="../images/tours/<tour>.gif" alt="<alt>" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>&lt;title&gt;</b>: &lt;caption&gt;</sub></p>
```

- The `<alt>` and `<caption>` come from the storyboard.
- An own-window tour's caption names its variable instead of the tab.
- The catalog gives each tour its page.

A new page, `docs/src/tours.md`, lists every tour's GIF:
- in the groups of the tour list;
- each under its title, with its caption and a link to its feature page.

It appears in `SUMMARY.md` after Getting Started. The README links it under its GIF: "Every tour, recorded".

### 6. Logging

The recorder logs:
- a `tour-record` group per tour (INFO, with `tour` and `case`);
- each step at DEBUG, with its index and kind;
- the result at INFO, with `frames`, `bytes` and `ms`;
- a refused recording at ERROR, with the step or the size.

## Not in this row

- Recording on Linux or Windows.
- Recording what the system shows outside the window.
- Video formats.
- Checking a GIF against the code that drew it. A GIF goes stale when the tour's look changes and its storyboard does not; recording all again is one command.

## Tests and Parts

**Tests**

`examples/screenshot/tests/` covers:
- storyboard parsing and its errors;
- frames merging;
- the palette limit;
- the changed rectangle;
- the size refusal;
- a selector that matches nothing.

These run on a small fixture view, not a tour.

`app/yard/tests/tour_gifs.rs` checks that:
- every tour in the catalog has a storyboard, a GIF and a manifest entry;
- each manifest hash matches its storyboard file;
- each GIF is 960 × 600 and at most 800 KB;
- each feature page and `tours.md` embed the tour's GIF with its alt text.

**Parts**
- `examples/screenshot` (the recorder).
- Each tour's `storyboard.toml`, and `app/yard/storyboard.toml`.

None has a stage. The GIFs and the manifest are made by the lead running the recorder on macOS, after review.

**Documents**
- Every tour's feature page, `tours.md`, `SUMMARY.md` and the README.
- The wiki's Home, which shows the README GIF.
