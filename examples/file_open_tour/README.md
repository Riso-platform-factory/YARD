# file_open_tour

A test extension for `file-associations`. When `app/yard/src/dev/review.rs` lists it as `("file_open_tour", file_open_tour::init)`, `cargo run -p yard dev` loads it into the running app.

In `cargo run -p yard dev` it is the **File open** tab, which explains each case and has a **Run in its own window** button per case; the tab itself does nothing. With `FILE_OPEN_TOUR` set, it runs as below, and the tour list does not claim the root. With `FILE_OPEN_TOUR=on`, it claims the file extension `yardnote` with `on_open_files` and shows a toast "Opened <n> file(s)" for each batch it receives. The toast shows the count only, never a name, as the logs do.

`product.toml` here is a review product: the sample app's values with its own name, identifier, and URL scheme (a `--dev` bundle must differ from the production app), and one file type, `YARD Note` (`yardnote`, `application/x-yardnote`, `rank = "owner"`). `yardnote` is a made-up extension that no application uses, so registering it changes no existing association.

Use a fresh home so that the user's real files are never touched: `YARD_HOME=/tmp/yard-files`. The lifecycle trace shows the groups with `YARD_LIFECYCLE=info,yard_shell=debug,yard_app=debug`.

## From the command line

| Command | What to look for |
|---|---|
| `cargo run -p yard dev` | No toast and no `file-open-tour-init`. |
| `FILE_OPEN_TOUR=on cargo run -p yard -- dev a.yardnote` | One toast "Opened 1 file(s)", after the window opens. `file-handler-register{extension=file_open_tour}`, then `files-ready{count=1}` with `file-open{extension=yardnote}` and `routed`, and `files-deliver{handler=file_open_tour, count=1}` around the tour's own `file-open-tour-batch`. No line holds `a.yardnote`. |
| `FILE_OPEN_TOUR=on cargo run -p yard -- dev a.yardnote B.YARDNOTE notes.txt folder` | "Opened 2 file(s)". `notes.txt` is refused with `no handler`, and `folder` with `no extension`, both `INFO`. |
| `FILE_OPEN_TOUR=on cargo run -p yard -- dev --flag a.yardnote` | The flag is skipped: "Opened 1 file(s)". |
| `cargo run -p yard -- dev a.yardnote` | Without the tour nothing claims `yardnote`: one `no handler` refusal, no toast. |

## From Finder (macOS)

Bundle the review product, then open files with it:

```sh
cargo xtask bundle macos --dev --config examples/file_open_tour/product.toml
```

| Action | What to look for |
|---|---|
| `plutil -p <app>/Contents/Info.plist` | `CFBundleDocumentTypes` with `YARD Note`, `Editor`, `Owner`, and `LSItemContentTypes` `vn.risotech.yard.file-open.yardnote`; `UTExportedTypeDeclarations` with that identifier, `public.data`, the extension `yardnote`, and the MIME type. |
| `open -a <app> --env FILE_OPEN_TOUR=on --env <PREFIX>_HOME=/tmp/yard-files x.yardnote` with the app closed | The app starts, and the toast "Opened 1 file(s)" shows in its first window. |
| The same with the app running | The running app shows the toast; no second app starts. |
| Two files at once | "Opened 2 file(s)" in one toast. |

## Registering with the system, then undoing it

These steps register the bundle with Launch Services. They touch only the made-up `yardnote` type.

1. Copy the app to a temporary folder under `~/Applications` with `ditto`, and register it: `lsregister -f <copy>`.
2. `mdls -name kMDItemContentType x.yardnote` names `vn.risotech.yard.file-open.yardnote`, not a `dyn.` type.
3. `open x.yardnote`, with no `-a`, opens it in the app.
4. Undo: quit the app, run `lsregister -u <copy>`, and remove the folder.

`lsregister` lives in `/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/`.

## Linux and Windows

They are not run here: YARD-testing is paused. On Linux, a second `a.yardnote` launch is forwarded to the running instance. On Windows, double-clicking a `.yardnote` file after installing the `--dev` bundle opens it.
