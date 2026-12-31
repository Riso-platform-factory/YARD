# File dialog tour

| Command | What to look for |
| --- | --- |
| `FILE_DIALOG_TOUR=open cargo run dev` | Click **Open file**. Choose one file. Its path appears below the button. |
| `FILE_DIALOG_TOUR=open-many cargo run dev` | Click **Open files**. Select several files. Each path appears on its own line. |
| `FILE_DIALOG_TOUR=folders cargo run dev` | Click **Open folders**. Select several folders. Each path appears on its own line. |
| `FILE_DIALOG_TOUR=mixed cargo run dev` | Click **Open files and folders**. On macOS, select a file and a folder. On Linux and Windows, select folders. Look for the folder chooser warning on Linux and Windows. |
| `FILE_DIALOG_TOUR=save cargo run dev` | Click **Choose save path**. The chooser starts in your home directory with `Untitled.txt` suggested. Confirm a name and look for its path below the button. The tour only returns the path. |

In `cargo run -p yard dev` it is the **File dialogs** tab: open it from the Tours list, or with **Tours: Open File dialogs** in the command palette. It does nothing until its tab is first selected. `FILE_DIALOG_TOUR=<case>` opens its tab on that case at startup.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

The `file-dialog` lifecycle group includes `extension=file_dialog_tour` and
`kind=open` or `kind=save`. Open cases also show the `files`, `directories`,
and `multiple` flags. Look for the debug line `shown`, followed by `chosen`
with the selected paths and their count. The save case reports a count of one.

Cancel any chooser to see `cancelled` below the button and at info level in the
trace. When the system cannot show a chooser, the card says so instead: on
Linux without a file chooser portal it names the package to install (a
`WARN`), and otherwise that the chooser could not be opened (an `ERROR`).

Without `FILE_DIALOG_TOUR`, the extension contributes nothing.
