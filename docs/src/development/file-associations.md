# file-associations: open the application's files from the system

<p><img src="../images/tours/file_open_tour.gif" alt="The startup file handler reports the delivered note" width="960" /></p>
<p><sub><code>FILE_OPEN_TOUR=on cargo run -p yard dev</code>: Deliver a sample note through the startup file event and read the Opened 1 file toast. Native runs receive these paths when the system opens an associated file.</sub></p>

An application built on YARD can open URLs with its own scheme, but not files: double-clicking a document in Finder, Files, or Explorer does nothing, and `my-app notes.labnote` on the command line drops the path. This slice lets an application declare the file types it opens in `product.toml`, registers them with each system when bundling, and delivers opened files to the extension that claims them, through the same single-instance path as URLs.

## Design

- **Declared once, in `product.toml`,** as Tauri's `bundle.fileAssociations` and electron-builder's `fileAssociations` do. Bundling turns it into each system's metadata.
- **Delivered like URLs.** On macOS, GPUI already passes a file opened from Finder to `on_open_urls` as a `file://` URL, at launch and while running; Zed's `OpenListener` splits `file://` from its own scheme there. On Linux and Windows the file comes as a command-line argument, and a second launch forwards it to the running instance as URLs are forwarded today.
- **Routed by file extension,** since a path has no host to name an extension.
- **The sources** are in the proposal.

## What a developer writes

```toml
# product.toml
[[file_types]]
name = "Lab Note"                   # shown by the system, for example in Finder's Kind column
extensions = ["labnote", "ln"]      # lowercase, without the dot
mime_type = "application/x-labnote"
role = "editor"                     # "editor" (the default) or "viewer"
rank = "owner"                      # "owner", "default" (the default), or "alternate"
```

```rust
// in the extension's init
ext.on_open_files(cx, &["labnote", "ln"], |paths, cx| {
    // runs on the main thread; paths are absolute
});
```

- **`[[file_types]]` is optional.** Without it, `Info.plist`, the `.desktop` file, and the `.iss` script are byte for byte what they are today. Only `install.sh` changes: it removes a MIME package that an earlier version with types left behind.
- **`rank`** says how strongly the application claims the type:
  - `owner`: the application defines this format;
  - `default`: it is a good choice to open it;
  - `alternate`: it can open it, but should not become the default.

### Validation

`yard_build_config` refuses a config that breaks these rules, naming the file and `file_types[<i>].<key>`, as it does for other keys. Unknown keys are refused.

- **`name`:** not empty, one line, and none of `{`, `}`, or control characters (Inno Setup).
- **`extensions`:** not empty. Each one:
  - is lowercase ASCII, starts with a letter or digit, and contains only `a-z`, `0-9`, `+` and `-`;
  - has no dot, so `md` is valid and `.md` or `tar.gz` are refused;
  - appears in only one entry.
- **`mime_type`:** one `type/subtype`, lowercase, with RFC 6838 token characters and no parameters. It cannot be under `x-scheme-handler/`, which belongs to `url_scheme`. It appears in only one entry.
- **`role`** and **`rank`:** one of the values above.

## Registering with each system

### macOS, `Info.plist`

- **`CFBundleDocumentTypes`:** one entry per `[[file_types]]`, with:
  - `CFBundleTypeName` from `name`;
  - `CFBundleTypeRole` from `role` (`Editor` or `Viewer`);
  - `LSHandlerRank` from `rank` (`Owner`, `Default`, or `Alternate`).
- **`rank = "owner"`:** the entry's `LSItemContentTypes` is `[<identifier>.<first extension>]`. That type is declared in `UTExportedTypeDeclarations`, with:
  - `UTTypeIdentifier`, `UTTypeDescription` (the `name`), and `UTTypeConformsTo = ["public.data"]`;
  - `UTTypeTagSpecification`: `public.filename-extension` set to the extensions, and `public.mime-type` set to `mime_type`.
- **Any other rank:** the entry uses `CFBundleTypeExtensions` and `CFBundleTypeMIMETypes`, and no type is declared. That way an application that opens `.md` or `.json` never redefines a type macOS already has.

### Linux, the `.desktop` file and shared-mime-info

- **`Exec=`** keeps `%U`, which passes both URLs and files. `%F` would break the URL scheme.
- **`MimeType=`** lists `x-scheme-handler/<url_scheme>;` first, then each `mime_type;`.
- **The MIME package:** the bundle adds `share/mime/packages/<identifier>.xml`. It has one `<mime-type>` per entry, with a `<comment>` from `name` and a `<glob pattern="*.<ext>"/>` per extension, and no `<glob-deleteall/>`.
- **`install.sh`:**
  - installs the package into `$data/mime/packages/` the way it installs the `.desktop` file (a temporary file, then `mv`, removed on failure), then runs `update-mime-database "$data/mime"` when that program exists, warning when it fails;
  - when this version has no `[[file_types]]`, removes a package an earlier version left, and runs `update-mime-database` again.

  `install.sh` has no uninstall mode today, and this slice does not add one.

### Windows, the Inno Setup script

- **`[Setup]`** gains `ChangesAssociations=yes` when there is at least one type.
- **Per extension, under `HKCU\Software\Classes`** (the installer already runs without administrator rights):
  - a ProgID `<identifier>.<ext>`, whose default value is `name`, with `uninsdeletekey`;
  - its `DefaultIcon`, `"{app}\<Name>.exe",0`;
  - its `shell\open\command`, `"{app}\<Name>.exe" "%1"` (with `dev ` before `"%1"` for `--dev`, as the URL command has);
  - `.<ext>\OpenWithProgids\<ProgID>`, an empty string with `uninsdeletevalue`, and `uninsdeletekeyifempty` on `.<ext>` and on `.<ext>\OpenWithProgids`.
- **The default value of `.<ext>` is never written,** so uninstalling never removes another application's association. An extension no other application claims opens with this one, and a shared one lists it under "Open with".

## Delivering opened files

### Into the running application

- **macOS, from Finder:** `yard_app` splits the batch it receives from `on_open_urls`:
  - `file://` URLs become paths, through `url::Url::to_file_path`, and go to `yard_shell::open_files`;
  - the rest go to `yard_shell::open_urls`, as today.

  A `file://` URL never reaches `open_urls`, so it never logs `wrong scheme`.
- **Every system, from the command line:** startup reads its own arguments, skipping:
  - the first argument when it is `dev` (a `--dev` bundle starts `<name> dev …`);
  - arguments starting with `-` before a `--`;
  - on macOS, `-psn_…`.

  An empty argument is skipped. An argument that is a `<url_scheme>:` URL is a URL. A `file://` URL is a path. Anything else is a path, made absolute against the current folder. On Windows, an argument like `C:\…` or `C:/…` is a path even if `url_scheme` is one letter.

  Startup cannot know which options take a value, so the value of an option written as two arguments (`--name value`, or AppKit's `-NSDocumentRevisionsDebugMode YES`) is read as a path. It is refused as `no extension` or `no handler` unless its extension is claimed. An application's own options are written `--name=value`.
- **A second launch on Linux and Windows** sends URLs and paths in the same version 1 message as today, each path as a `file://` URL from `Url::from_file_path`. Paths are made absolute by the second process, before sending, because the running instance has another current folder. A path that is not valid UTF-8 is dropped with a `WARN` in the diagnostic log (`log::warn!`), which counts it without naming it. The running instance splits the message as macOS does. A `file://` URL that does not give a local path (another host, or broken percent-encoding) is dropped with an `INFO` that counts it without naming it, on every system.
- **On macOS, a launch** delivers its command-line paths. macOS itself keeps one instance of a bundled app, so there is nothing to forward.

### To the extension

- **`yard_shell::open_files(cx, Vec<PathBuf>)`** is called with every batch.
- **Waiting for a window:** a batch that arrives before startup has loaded the extensions and opened its first window is kept. Startup calls `yard_shell::files_ready(cx)` right after opening that window, and the kept batches are delivered in order. A document application can then add its view to a window that exists. `yard_test`'s `TestApp` calls it too, after opening its window, so an extension's tests can open files with `yard_shell::open_files`.
- **`Extension::on_open_files(cx, extensions, handler)`:**
  - claims file extensions without the dot, in any case: they are lowercased, so `LabNote` claims `labnote`;
  - an empty claim, or one that starts with a dot, logs an `ERROR` and is ignored;
  - an extension registers once, and a second call logs an `ERROR` and is ignored;
  - a file extension has one owner: a claim on one already claimed logs an `ERROR` and is ignored;
  - a disabled extension (`extension-toggle`) registers nothing.
- **Routing:** each path goes to the owner of its lowercased extension. A batch is split by owner, keeping the order of paths, and each owner's handler is called once with its paths.
- **The path is not checked:** the handler gets a path that may not exist yet (`my-app new.labnote`) and decides what to do.

### Refused paths

Each refused path is an `INFO` inside its `file-open` group:

- **`no extension`:** the path has none, a folder for example;
- **`no handler`:** no extension claims it.

## Stages

- **Production parts changed in place:** `yard_build_config/config`, `yard_app/startup`, `yard_shell/shell`, `yard_shell/instance`, and `yard_test/harness`. Their tests run before the change is stamped, and they are stamped again after the review, by the standing approval.
- **The bundle changes** are in `tooling/xtask/src/dev/bundle*`, which is dev tooling.
- **The test extension** is listed in `app/yard/src/dev/review.rs` while under review, and taken out after.

## Logging

- **`files-open{count}`** surrounds each batch given to `open_files`, and `files-ready{count}` surrounds the delivery of kept batches.
- **`file-open{extension}`**, per path, surrounds its routing:
  - names the extension only when an extension claims it;
  - contains `debug!("routed")`, or the refusal.
- **`files-deliver{handler, count}`** surrounds each call of a handler, where `handler` is the extension's name and `count` the number of paths, with `debug!("delivered")` after the call returns. What the handler logs is inside it.
- **`file-handler-register{extension}`** surrounds `on_open_files`.
- **Privacy:** paths can hold a user name or a document's title, so no log line holds a path or a file name, only counts and claimed extensions. This is the URL route's rule.
- **The second launch** logs how many URLs and paths it forwarded, as it logs URLs today.
- **The running instance** logs `received urls=<n> paths=<n>` for each message. An item that is neither the product's URL nor a `file://` URL (another scheme, for example) is still ignored with `not a URL, ignored ignored=<n>`, as today.

## Tests

Written first, by a worker who does not write the code:

- **Config:** each rule above, the defaults (`role = editor`, `rank = default`), and no `file_types` meaning none.
- **Bundles, with the fake runner and the existing bundle tests:**
  - macOS `Info.plist`: for an `owner` type and for a `default` type, and nothing new without `file_types`;
  - Linux: `.desktop` `MimeType=`, the MIME package's XML, and `install.sh` (install, and an upgrade to a version without types) in the existing `install.sh` tests;
  - Windows: the `.iss` `[Setup]` and `[Registry]` lines, including `--dev`.
- **Arguments:** `dev` skipped, flags skipped, `--`, relative paths made absolute, `file://`, the product's URL, `C:\x.labnote` with a one-letter scheme, and a non-UTF-8 path on Linux.
- **The instance message:** a mixed batch of URLs and paths sent by a second launch arrives split, with the paths absolute.
- **Routing, with `yard_test`:**
  - delivery to the owner;
  - batching by owner, in order;
  - the uppercase `NOTE.LABNOTE`;
  - `no extension` and `no handler`;
  - a duplicate claim, and a second registration;
  - batches kept until `files_ready`, then delivered in order;
  - a disabled extension.
- **macOS split:** a mixed `on_open_urls` batch sends `file://` to `open_files` and the rest to `open_urls`, with no `wrong scheme`.
- **Logging:** the groups, their fields, and that no path or file name appears, in a test file of its own, run 20 times.

### The test extension, `examples/file_open_tour`

In `cargo run -p yard dev` it is the **File open** tab, with a **Run in its own window** button per case; with `FILE_OPEN_TOUR` set it runs as below. With `FILE_OPEN_TOUR=on`, it claims `yardnote` and shows a toast "Opened <n> file(s)" for each batch. The toast gives the count only, not the name.

### The lead's run on this Mac

The run uses a review `product.toml` with a type `yardnote`, a made-up extension no application uses, and the bundle is checked first:
- `cargo xtask bundle macos --dev --config <review product>`;
- `plutil` reads `CFBundleDocumentTypes` and `UTExportedTypeDeclarations`.

Then opening files:
- cold and warm, with `open -a <app> --env <PREFIX>_HOME=<tmp> --env <PREFIX>_LIFECYCLE=… x.yardnote`, and from the command line with `cargo run -p yard -- dev x.yardnote` (after `cargo run`'s `--`, so that Cargo does not pass the `--` on);
- after copying the app into a temporary folder under `~/Applications` and registering it with `lsregister -f`:
  - `mdls` shows the exported type;
  - `NSWorkspace` names the app as the one that opens `x.yardnote`;
  - `open x.yardnote` opens it.

  Then `lsregister -u` and the folder is removed. Nothing changes the defaults of existing types.

Linux and Windows are not run: YARD-testing is paused (Actions quota).

## Not in this slice

- **Folders.** Linux's `inode/directory` would take over the user's file manager, as Zed found, and Windows needs `Directory\shell` and, on Windows 11, a packaged shell extension (#38). A folder given on the command line is refused as `no extension`.
- **A catch-all handler** for every extension.
- **Choosing a type's identifier on macOS** (a `uti` key), for example to claim `net.daringfireball.markdown` instead of listing `md`.
- **Windows "Default apps":** `Capabilities\FileAssociations` and `RegisteredApplications`.
- **Icons per document type.** Documents show the application's icon.
- **Uninstalling on Linux.** `install.sh` has no uninstall mode.
- **Paths that are not valid UTF-8** on Linux. They are dropped, because the version 1 message is UTF-8.
