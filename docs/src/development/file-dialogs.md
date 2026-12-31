# file-dialogs: open and save dialogs through the extension handle

<p><img src="../images/tours/file_dialog_tour.gif" alt="Requesting a file through the headless dialog service" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>File dialogs</b>: Press Open file and leave the result area visible. In a native run the system file chooser appears outside this window.</sub></p>

An extension that reads or writes the user's files needs the system's own dialogs to choose them: the open panel and the save panel on macOS, the file chooser portal on Linux, the common item dialogs on Windows. GPUI draws them already (`App::prompt_for_paths`, `App::prompt_for_new_path`). This slice gives them to extensions through the extension handle, the way `Extension::prompt` gives the system's questions, with the lifecycle group and the diagnostic lines every engine has.

## What an extension calls

```rust
// Choose files or folders to open.
ext.choose_paths(
    gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Import".into()) },
    cx,
    |result: Result<Option<Vec<PathBuf>>, FileDialogError>, cx| { /* … */ },
);

// Choose where to save a new file.
ext.choose_new_path(&directory, Some("Untitled.txt"), cx, |result: Result<Option<PathBuf>, FileDialogError>, cx| { /* … */ });
```

- Both are methods of `yard_shell::Extension`, beside `prompt`. The options are GPUI's own `PathPromptOptions`.
- The dialog belongs to the application, not to a window, as GPUI's does: the call takes `&mut App`.
- The callback runs once, later, on the main thread, inside the call's group:

  | What happened | The callback gets |
  |---|---|
  | the user chose | `Ok(Some(..))`; an empty selection stays `Some([])` |
  | the user cancelled, or the dialog went away without an answer | `Ok(None)` |
  | Linux has no file chooser portal: no portal service runs, or it has no file chooser | `Err(FileDialogError::Unavailable)` |
  | the system could not show the dialog for another reason | `Err(FileDialogError::Failed)` |

- **A dialog that could not open is not a cancelled one,** and the caller tells the user: only it knows where the request came from. `error.message(cx)` gives the text in the current language, without a path or the system's own text, for a toast or a status line. `FileDialogError` belongs to `yard_ui`, since the file drop target's chooser fails in the same two ways; `yard_shell` exports it too.
- `files` and `directories` both `false` is the caller's mistake and is refused before any dialog: the callback gets `Err(Failed)`.
- `files` and `directories` both `true`: macOS lets the user pick either. Linux and Windows cannot mix them, and GPUI then shows a folder chooser; the handle says so with a warning in the trace, and an extension that needs both asks `cx.can_select_mixed_files_and_dirs()` first.
- `choose_new_path` starts in `directory` with `suggested_name` in the name field. The system's dialog asks before replacing an existing file, as each system does. The path is returned, never created or written: the extension writes it.

## Logging

- A lifecycle group `file-dialog{extension, kind}` (`kind` is `open` or `save`; `open` adds `files`, `directories`, `multiple`) surrounds the dialog from the call until the callback has run. The waiting is spawned with `.instrument(span)`, so its lines stay in the group.
- `debug`: `shown`, then `chosen` with the number of paths and `outcome = "chosen"`. No chosen path is logged.
- `info`: `cancelled` (the user's own choice), `no answer` (the dialog went away), and the refusal of `files` and `directories` both `false`.
- `warn`: files and folders asked together on a system that cannot mix them.
- The system could not show the dialog, also in the diagnostic log, classified and without GPUI's message (which can hold a path): `warn` `could not show file dialog: unavailable` when Linux has no file chooser portal, and `error` `could not show file dialog: failed` otherwise. No log holds a chosen path. On Windows, GPUI also answers with an error when the window that owns the dialog closes before or while it is shown; that is logged as `error` too, since telling it apart would mean matching GPUI's message.

## Parts

One part, `yard_shell/file_dialog`, in `crates/yard_shell/src/file_dialog.rs`. It adds the two methods to `Extension` without changing the production part `yard_shell/shell`.

- **Acceptance tests** (in `crates/yard_shell/tests/`), with GPUI's test platform (`simulate_path_prompt_response`, `simulate_new_path_selection`): the paths reach the callback; each row of the table above for both dialogs; the callback runs once; the refusal shows no dialog; the options reach GPUI unchanged; and, in their own files, the group, its fields, and the levels above.
- **Test extension** `examples/file_dialog_tour`, named in `review.rs` while the part is under review. In `cargo run -p yard dev` it is the **File dialogs** tab, opened from the Tours list or with **Tours: Open File dialogs**; it does nothing until the tab is first selected, and `FILE_DIALOG_TOUR=<case>` opens the tab on that case at startup. With `FILE_DIALOG_TOUR=open`, `open-many`, `folders`, `mixed`, or `save`, a root card has a button that opens that dialog and shows what came back: the paths, `(no paths)` for an empty selection, `cancelled`, or the message of a dialog that could not open.
- **Run by the lead on macOS** with every case. Linux and Windows build in the runner checks; their dialogs need a person, so they are run by hand on those systems when the user has one, and the report says which were run.

## Not in this slice

- File type filters and a starting folder for the open dialog: GPUI at the pinned revision has neither. `// TODO(file-dialogs-filters): filters and a starting folder for choose_paths. Unblocked when GPUI's PathPromptOptions has them.`
- A dialog drawn by YARD when the system has none (Zed falls back to its own path picker): the extension gets `Err(Unavailable)`, whose message names the package to install.
- Reading or writing the chosen files, recent files, and sandbox bookmarks (`mac-app-store`).
