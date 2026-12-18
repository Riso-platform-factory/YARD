# Clipboard and drag-and-drop tour

This tour exercises `clipboard-dnd` (#66): the clipboard on the extension handle (part A), the file drop target (part B), and drags between components (part C).

In `cargo run -p yard dev` it is the **Clipboard and drag** tab: open it from the Tours list, or with **Tours: Open Clipboard and drag** in the command palette. It does nothing until its tab is first selected. `CLIPBOARD_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Clipboard and drag". An unknown case logs a `WARN` and draws nothing.

**The real clipboard:** the tour never reads or writes the system clipboard on its own. It writes only when you press a Copy button and reads only when you press a Paste button. A copy that passes its checks is handed to the system and normally replaces what you had on the clipboard; a refused copy leaves the clipboard as it was. GPUI does not say whether the system accepted the value, so the status line says that it was handed over, not that it arrived.

## Running it

```sh
CLIPBOARD_TOUR=<case> YARD_LIFECYCLE=debug cargo run -p yard dev
```

Use a fresh home (`YARD_HOME=/tmp/yard-clipboard`) so your real files are never touched.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `clipboard` | Press "Copy text", then paste in another app; copy some text in another app and press "Paste text"; press "Copy image" and paste into an image editor; press "Copy files". | The text (with Vietnamese and an emoji) arrives intact; pasted text shows in the status line with its length. The image arrives on macOS and Windows; on Linux the status says images cannot be copied there. "Copy files" says file lists cannot be copied on any system with this GPUI (`TODO(clipboard-files)`). Pasting an image that is not PNG, or a very large one, is refused with a reason. `clipboard-read{kind}` and `clipboard-write{kind}` end with a `debug` result; no text, bytes, or paths in the log. |
| `drop` | Drag some files from the file manager over each target and drop them; drag a folder; drag a mix of a `.png` and a `.txt` onto the image-only target; press "Choose files" and "Choose folder". | While dragging, the target under the pointer lights up and says whether it will accept. "Any files" takes files; "Images only" takes `.png` and `.jpg` and refuses a mixed batch whole; "Files and folders" also takes a folder. Each target has its own status line, which names how many files arrived, or why they were refused, and is read out each time. The choosers give the same results. `file-drop{files}` with a `debug` result and no file names; the choosers log the chosen paths at `debug` in the lifecycle trace, as `file-dialogs.md` says. |
| `drag` | Drag an item from the left list to the right; drag one onto the board's inner column that refuses it; press `escape` during a drag; use "Move to…" from the keyboard. | A small preview follows the pointer; only the list under it lights up. Dropping moves the item; the refusing column refuses; `escape` or releasing outside cancels with nothing changed. "Move to…" moves the same way and focus stays in the window. Each result is read out, also when it repeats. `component-drag` with a `debug` result. |
| Accessibility (with `drop` and `drag`) | Read the tree with VoiceOver (macOS), Accessibility Insights (Windows), or Accerciser (Linux). | Drop targets as labelled groups with their buttons; status lines announced politely; every drag has its "Move to…" alternative. |
