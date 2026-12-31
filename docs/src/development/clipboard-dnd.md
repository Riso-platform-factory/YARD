# clipboard-dnd: the clipboard, dropped files, and drags between components

<p><img src="../images/tours/clipboard_dnd_tour.gif" alt="Clipboard dnd: Copy and paste text through the in-memory clipboard, then read the pasted text and length." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Clipboard and drag</b>: Copy and paste text through the in-memory clipboard, then read the pasted text and length.</sub></p>

Applications copy and paste text and images, accept files dragged in from the system's file manager, and let the user drag items between parts of a window. YARD copies text in a few components, but an extension has no clipboard API, no drop target, and no way to drag between its components. `clipboard-dnd` adds a clipboard API on the extension handle, a file drop target in `yard_ui`, and typed drags between components.

The research behind this contract is kept by the lead. Its sources:
- GPUI at the pin: `ClipboardItem` and its entries, the platform clipboards (macOS, Windows, X11, Wayland), `FileDropEvent` and `ExternalPaths`, `on_drag`, `on_drop::<T>`, drag previews, and `stop_active_drag` (Apache-2.0);
- Zed's project panel, tabs, and editor drops, as design only (GPL);
- YARD's file dialogs, `file-open`, the extension handle, and `accessibility.md`;
- Electron `clipboard` and drag events, Tauri, Qt `QClipboard`/`QDrag`/`QMimeData`, Flutter `desktop_drop` and `super_clipboard`.

## What the pinned GPUI can and cannot do

YARD uses GPUI's clipboard as it is at the pin and does not patch GPUI in this slice. What the pin cannot do is said here and reported as unavailable, never faked (for example, never by writing paths as text):

- **Writing:** text on every system; PNG images on macOS and Windows; file lists nowhere (`TODO(clipboard-files)`). GPUI's write returns no status, so YARD can say that a value passed its checks and was handed to the system, not that the system accepted it.
- **Reading:** GPUI returns one representation of what is on the clipboard, chosen by the system (macOS and Wayland prefer text, X11 an image); asking for another kind then gives nothing, even if the clipboard also holds it (`TODO(clipboard-typed-reads)`). Linux file-list reads are not supported by the pin.
- **Size:** GPUI reads the whole clipboard item before YARD sees it; YARD's limits then refuse what is too large, but they cannot stop that first read (`TODO(clipboard-bounded-reads)`).
- **GPUI's own logs** write a refused drop's URL (Linux) and unknown clipboard format names (Windows). YARD's log sinks withhold both and write a fixed line instead ([log-privacy](./log-privacy.md)); GPUI's error-kind lines are kept.

An upstream GPUI change unblocks each of the first three.

## The clipboard on the extension handle

- `ext.read_clipboard(cx, kind)` and `ext.write_clipboard(cx, value)` for `ClipboardValue::Text`, `Image` (encoded PNG only), and `Files` (local paths, in order).
- **Results:** a read returns the value, nothing of that kind, or a refusal with a fixed reason (unavailable on this system, too large, invalid); a write reports success or a refusal and checks the value before it touches the system's clipboard, so a refused write leaves the clipboard as it was.
- **Limits:** text at most 4 MiB; an image at most 16 MiB, a PNG whose header says at most 8192 pixels on a side and 16 megapixels; at most 256 paths. YARD checks a clipboard image's header and does not decode it: an application that shows it uses `yard_ui::Image`, which decodes within its own limits. Other image formats on the clipboard (TIFF, BMP, JPEG) are reported unavailable.
- **Only on request:** an extension reads or writes the clipboard only in answer to a user's action (a Copy or Paste command or button); YARD never reads it on its own (not on focus, hover, or rendering).

## Dropping files

- `FileDropTarget::new(id, label)` accepts files (and, when asked, folders), optionally only some suffixes.
- **While dragging over it:** no file system work: a decision from the paths' suffixes and the target's policy alone. Only the innermost target under the pointer shows `drop_target_background` and `drop_target_border` and says whether it will accept; leaving, cancelling, or dropping clears it.
- **On drop:** at most 256 paths (more are refused before any file system work); the batch is checked off the UI thread, with a time limit (a slow or stalled mount ends as a refusal, never a frozen window); an accepted batch reaches the application once, as `FilesDropped { paths }`; a batch with anything refused is refused as a whole, with a fixed reason.
- **Paths:** delivered as the system gives them (no symlinks resolved); names that are not UTF-8 are kept as paths.
- **Keyboard:** each target has a "Choose files" button, and a "Choose folder" button when it takes folders (the system dialogs cannot always choose both at once); their results go through the same checks and the same event. An answer that arrives after the target left the window is ignored.
- **Status:** a status line says the result; it is announced politely on every system (it carries its text as its value as well as its name, as toasts do).
- No log holds a chosen or dropped path, neither the file dialogs' (`file-dialogs.md`) nor the `file-drop` group's.

## Dragging between components

- A source gives a typed payload with an application id (never the content) and a small preview; a target says which payload types it accepts and checks again when the drop lands.
- **One destination:** the innermost target under the pointer that takes the payload's type both shows the hover and receives the drop; the same choice decides both. A file drop target takes only files from the system and never stands in the way of a component drag or a tab drag.
- `escape`, a release outside a target, or the source or the hovered target leaving the window cancels: the preview goes away and nothing changes.
- Within one window. Every drag has a keyboard or menu alternative ("Move to…") that runs the same application action; focus stays in the window afterwards, on the source if it is still there, or else on the destination.

## Accessibility

- A drop target is a labelled group with its "Choose files" button; the result of a drop or a move is announced politely, every time, also when it is the same as the one before. A file chooser that could not open says so there ([`FileDialogError`](./file-dialogs.md)), and is not told as a cancelled one.
- Drag sources and targets are reachable from the keyboard through their alternatives; a drag never is the only way.

## Logging

| Group | When |
|---|---|
| `clipboard-read{kind}` | an extension reads the clipboard; it ends with a `debug` line carrying `result` |
| `clipboard-write{kind}` | an extension writes the clipboard; it ends with a `debug` line carrying `result` |
| `file-drop{files, result}` | files are dropped on a target (`files` is a count) |
| `component-drag{result}` | a drag between components ends (dropped or cancelled) |

Hover changes log at `trace`; expected refusals are an `info` with a fixed reason. No text, image bytes, path, file name, suffix, URI, payload, or system error text appears in any line.

## Tests

- **Clipboard:** each kind read and written with GPUI's test clipboard; nothing of the asked kind; limits (large text, large image, a decompression bomb, too many paths); a refused write leaves the clipboard unchanged; unavailable kinds report unavailable (an injectable adapter simulates each system).
- **File drops:** simulated drop events (entered, pending, submitted, exited) through the window; accepted and refused kinds and suffixes, folders with and without opt-in, mixed batches refused whole, exactly one delivery, nested targets, hover clearing on exit, cancel, and unmount; non-UTF-8 names; "Choose files" through the same path.
- **Drags:** a typed drag with its preview; a target refusing a type; `escape` and a release outside cancel without changes; the keyboard alternative runs the same action.
- **Accessibility:** labels, the status announcement, the keyboard alternatives.
- **Logging,** in a file of its own, run 20 times, with sentinel text and paths that must not appear.

### The test extension

`examples/clipboard_dnd_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Clipboard and drag** tab, opened from the Tours list or with **Tours: Open Clipboard and drag**; it does nothing until the tab is first selected, and `CLIPBOARD_TOUR=<case>` opens the tab on that case at startup. It never touches the real clipboard on its own: it writes only when the person presses a Copy button and reads only when they press a Paste button.

| Case | What it shows |
|---|---|
| `clipboard` | Copy text (with Vietnamese and emoji), Copy image (a fixture), Copy files (shows "unavailable" where the pin cannot), and Paste buttons for each kind, with what was read in a status line. |
| `drop` | Two drop targets (any files; only `.png` and `.jpg`), and one that also takes folders; their status lines; "Choose files". |
| `drag` | Two lists: drag an item from one to the other, cancel with `escape`, and the "Move to…" button that does the same. |

## Stages

Done. `yard_shell/clipboard` (the clipboard on the extension handle) and `yard_ui/drag_drop` (the file drop target and drags between components) were written in `src/dev/` and promoted (`ed92bdb`). No other production part changed; the `yard_ui` locales gained their strings.

## Parts

- **A:** the clipboard service on the handle.
- **B:** the file drop target.
- **C:** drags between components.
- **D:** the tour.

## Not in this slice

- Patching GPUI: writing file lists anywhere and images on Linux (`TODO(clipboard-files)`), and GPUI's own logs.
- Rich formats, any MIME type, animated or vector images, clipboard history or watching, the Linux primary selection on the handle, cut of files.
- Dragging out to the system, promised or remote files, and drags between windows.
