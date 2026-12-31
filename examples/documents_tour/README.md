# Documents tour

This tour exercises `documents` (#70): recent documents and Open Recent (part A), unsaved documents and the close check (part B), drafts of unsaved documents kept across a crash (#172), file watching (part C), and the data folder per extension (part D).

In `cargo run -p yard dev` it is the **Documents** tab: open it from the Tours list, or with **Tours: Open Documents** in the command palette. It does nothing until its tab is first selected. `DOCUMENTS_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Documents". An unknown case logs a `WARN` and draws nothing.

It touches only files it creates inside `YARD_HOME`. It never calls the system's recent lists, never opens Finder, Explorer, or a system file dialog, and passes its own paths to the application through its buttons.

## Running it

```sh
DOCUMENTS_TOUR=<case> YARD_LIFECYCLE=debug YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

Use a fresh home each run; the `recent`, `drafts`, and `data` cases ask you to run again with the same home.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `recent` | Press "Open the first notes.note", "Open the second notes.note" (same name, another folder), and "Open a note, then delete it". Then File → Open Recent… (on macOS also the Dock icon's menu). Choose each entry. Then Clear Recent Documents. Quit and run again with the same home before clearing to see the list kept. | The picker lists the three notes, newest first; the two `notes.note` show their parent folders. Choosing one reopens it on the card. The deleted one is removed with a short message. After Clear the picker is empty, and stays empty after a restart. `recent-record`, `recent-open` (`result` on its `debug` line), `recent-clear`; no path or file name in any line. |
| `unsaved` | Type in both notes (two documents from two extensions). Close the window: press Cancel. Press "Make the next save fail", close, Save All. Close again, Save All. On another run, type, close, and Discard All. | The prompt names both notes, with Save All, Discard All, Cancel (escape is Cancel). Cancel keeps everything. A failed save keeps the window open with the note still unsaved (one `WARN`). Save All then closes. Discard All closes, and the note files keep their original bytes. `document-close-check` ends with `answer` and `outcome`; no title in any line. |
| `drafts` | Type in the draft note and wait for "Draft saved". Press "Abort the app", then run again with the same home and open the case again. Press "Restore", then close the window and choose Save All. On another run, type, abort, run again, and press "Discard". On a third run, type, close the window, and choose Discard All, then run again. | Typing shows "Unsaved changes", then "Draft saved" about half a second after the last key (at most 5 seconds while typing). After the abort the card shows the draft's text with Restore and Discard, and the note is read-only until one is chosen. Restore puts the text back as an unsaved edit; the note's file keeps its old bytes until Save All. Discard removes the draft, and a later run shows nothing to restore. Discard All and Save All leave no draft. Switching to another case or closing the card ends the note like closing an editor without saving, and its draft is removed. `document-draft-write{extension, bytes}`, `document-draft-delete{extension}`, `document-drafts-recover{extension, count}`; no key, title, path, or text in any line. |
| `watch` | Press "Watch the note", then "Change", "Replace (atomic save)" twice, "Delete", "Recreate", "Rename", then "Remove the folder" and "Make the folder again", then "Change". Close the card. Then, in a new run, the same with "Watch by polling". Use `YARD_LIFECYCLE=trace` for this case to see the batches. | The status line shows each batch: Changed, Changed, Changed, Removed, Changed, then Renamed where the system pairs the rename (Linux), or Removed where it cannot (macOS, polling). "Remove the folder" shows Folder removed and the watch stays; "Make the folder again" shows Rescan within about 5 seconds (about a second when polling), and the next "Change" shows Changed. Closing the card ends the watch (no more events after it). Polling shows the same within about a second. `file-watch{extension, polling}` with batch counts at `trace`; no path in any line. |
| `data` | Press "Use the data folder", "Write a marker", "Read the marker". Quit, run again with the same home, read again. Quit, delete `YARD_HOME/data/extensions/ext-documents_tour`, run again. Then press "Put a file in the way" and "Use the data folder". | The folder is created on first use; the marker reads back, also after the restart. After removal it is created again, empty. A file in the way is refused with a typed reason and left untouched. `extension-data-dir` with `created` or `existing`; no path in any line. |
