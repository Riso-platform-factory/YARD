# Opening Files

An application can declare the file types it opens in [`product.toml`](./product-config.md). Bundling registers them with each system, so double-clicking a document in Finder, Files, or Explorer opens it in the application. Files passed on the command line (`my-app notes.labnote`) take the same way. Each file is delivered to the extension that claims its file extension.

## Declaring File Types

```toml
# product.toml
[[file_types]]
name = "Lab Note"                   # shown by the system, for example in Finder's Kind column
extensions = ["labnote", "ln"]      # lowercase, without the dot
mime_type = "application/x-labnote"
role = "editor"                     # "editor" (the default) or "viewer"
rank = "owner"                      # "owner", "default" (the default), or "alternate"
```

- **`rank`** says how strongly the application claims the type:
  - `owner`: the application defines this format;
  - `default`: it is a good choice to open it;
  - `alternate`: it can open it, but should not become the default.
- **`[[file_types]]` is optional.** Without it, bundles declare no document types.

### Rules

- **`name`:** not empty, one line, and none of `{`, `}`, or control characters.
- **`extensions`:** not empty. Each is lowercase ASCII (`a-z`, `0-9`, `+`, `-`), starts with a letter or digit, has no dot, and appears in only one entry.
- **`mime_type`:** one lowercase `type/subtype` with no parameters, not under `x-scheme-handler/`, and in only one entry.

## Receiving Files in an Extension

Claim file extensions once, in the extension's `init`:

```rust
ext.on_open_files(cx, &["labnote", "ln"], |paths, cx| {
    // runs on the main thread; every path is absolute
});
```

- **Claims are case-insensitive.** `LabNote` claims `labnote`, and `NOTE.LABNOTE` is delivered to it.
- **One owner per file extension.** A claim on an extension another extension already owns logs an `ERROR` and is ignored. So does an empty claim, one that starts with a dot, or a second `on_open_files` call from the same extension.
- **Batches by owner.** Files opened together (several selected in Finder, or several arguments) reach each owner in one call, in their order.
- **After the first window.** Files that arrive while the application starts are kept until its extensions are loaded and its first window is open, so a handler can add a view to that window.
- **The path is not checked.** It may not exist yet (`my-app new.labnote`); the handler decides what to do.

### Refused Files

Each refused file is an `INFO` inside its `file-open` group:

- **`no extension`:** the path has none, a folder for example;
- **`no handler`:** no extension claims it.

## From the Command Line

Startup reads its own arguments:

- **Skipped:** a leading `dev`, empty arguments, and options starting with `-` before a `--`.
- **URLs:** an argument with the product's `url_scheme` goes to [URL routing](./opening-urls.md).
- **Files:** a `file://` URL or anything else is a file, made absolute against the current folder.
- **Option values:** startup cannot know which options take a value, so write an application's own options as `--name=value`. A value given as a separate argument would be read as a file, and refused unless its extension is claimed.

On Linux and Windows, a second launch forwards its URLs and files to the running instance and exits, as it does for URLs. The second launch makes paths absolute before sending them.

## What Bundling Registers

- **macOS:** `CFBundleDocumentTypes` in `Info.plist`. An `owner` type also declares its own type identifier, `<identifier>.<first extension>`, in `UTExportedTypeDeclarations`. Other ranks list extensions and the MIME type only, so an application that opens `.md` never redefines a type macOS already knows.
- **Linux:** the `.desktop` file's `MimeType=` lists each MIME type, and a shared-mime-info package maps the extensions to them. `install.sh` installs the package and runs `update-mime-database`.
- **Windows:** the installer registers a ProgID per extension under `HKCU\Software\Classes`, with `OpenWithProgids`, and never overwrites another application's default.

Folders are not registered: a folder given on the command line is refused as `no extension`.

## Testing

`yard_test`'s `TestApp` is ready for files once it has booted, so a test can call `yard_shell::open_files(cx, paths)` and check what the extension did.

## Privacy in Logs

Paths can hold a user name or a document's title. YARD's logs record counts and claimed file extensions only, never a path or a file name.
